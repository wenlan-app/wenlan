// SPDX-License-Identifier: Apache-2.0

//! Tool sync off takes a team's rules, the locked ones too, out of what
//! Wenlan wrote before (UX-RULE-SHARE-9): its part of each AI tool's rule
//! file, and the local rule files of each copy of a repository. The person's
//! own rules stay in every file as they are, and nothing new is delivered.
//! Tool sync on writes the team's rules again at the next sync.

use super::*;
use wenlan_core::rulesync_team_part::{part_of_generated, taken_out};

/// Runs with the scheduler's pass while tool sync is off. With nothing of a
/// team's left, it only reads.
pub(crate) async fn take_out_team_rules_while_off() {
    // Under the lock, so a delivery that began before the switch is done.
    let serial = crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await;
    let worker = tokio::task::spawn_blocking(move || {
        let _serial = serial;
        // No tool home of its own (a scratch daemon): nothing was written.
        let Ok(setup) = Setup::system() else {
            return;
        };
        if wenlan_core::rulesync_personal::enabled() {
            return;
        }
        let taken = setup
            .take_out_team_rules(&wenlan_core::shared_space::settings_path())
            .unwrap_or_else(|error| {
                let mut failed = report("");
                failed.block(Code::ReadFailed, format!("{error:#}"));
                failed
            });
        // Once per state, not again on every pass. A checkout says its own.
        for (message, _) in newly_undelivered(&taken.blocked, &taken.blocked_codes) {
            tracing::warn!("[rules setup] tool sync off left team rules in place: {message}");
        }
    });
    if let Err(error) = worker.await {
        tracing::warn!(%error, "[rules setup] taking the team rules out stopped");
    }
}

impl Setup {
    /// Takes the team's rules out of the files of a setup that is in use. A
    /// file whose team part was changed by hand is left as it is and named
    /// in the report. What stops one file never stops the others.
    pub(crate) fn take_out_team_rules(&self, settings: &Path) -> Result<RulesSyncReport> {
        let mut result = report("Took the team's rules out of the tool files");
        if self.load_if_present()?.is_none() {
            return Ok(result);
        }
        let _lock = self.lock()?;
        let Some(manifest) = self.load_if_present()?.filter(|manifest| manifest.adopted) else {
            return Ok(result);
        };
        if let Err(error) = self.take_out_of_tool_files(manifest, &mut result) {
            result.block(Code::ReadFailed, format!("{error:#}"));
        }
        if let Some(checkouts) = self.take_out_checkout_rules(settings) {
            result.written.extend(checkouts.written);
            result.blocked.extend(checkouts.blocked);
            result.blocked_codes.extend(checkouts.blocked_codes);
        }
        Ok(result)
    }

    fn take_out_of_tool_files(
        &self,
        mut manifest: Manifest,
        result: &mut RulesSyncReport,
    ) -> Result<()> {
        let root = self.home_files()?;
        self.recover_pending(&root, &mut manifest)?;
        for removal in removals(&root, &manifest, result) {
            let path = removal.path.clone();
            let applied =
                self.apply_batch(&root, &mut manifest, vec![removal], BatchMode::Continue);
            let why = match applied {
                Ok(outcomes) => {
                    let done = outcomes.iter().all(|(_, o)| *o == ApplyOutcome::Applied);
                    if done {
                        result.written.push(path.display().to_string());
                        continue;
                    }
                    "the file changed meanwhile".to_owned()
                }
                Err(error) => {
                    // The saved setup still names the write that stopped.
                    manifest = self.load()?.context("the saved setup is gone")?;
                    format!("{error:#}")
                }
            };
            block_path(
                result,
                &path,
                Code::DeliveryFailed,
                format!(
                    "{}: the team's rules are still in it ({why}); Wenlan tries again",
                    path.display()
                ),
            );
        }
        Ok(())
    }

    /// The same for each copy of a repository, as Restore does it: with no
    /// team page for any repository, every team block goes. `None` when no
    /// copy holds one.
    pub(crate) fn take_out_checkout_rules(&self, settings: &Path) -> Option<RulesSyncReport> {
        crate::rulesync_checkout::may_hold_team_rules(self).then(|| {
            crate::rulesync_checkout::refresh(
                self,
                &RenderSession::new(&self.binary),
                settings,
                None,
                &crate::skill_grow::ToolFileLines::nothing_generated(),
                false,
            )
        })
    }
}

fn removals(root: &FileRoot, manifest: &Manifest, result: &mut RulesSyncReport) -> Vec<Pending> {
    let mut removals = Vec::new();
    for (path, record) in manifest.active_deliveries() {
        let Some(part) = delivered_part(&record.kind) else {
            continue;
        };
        let seen = match root.read(path, false) {
            Ok(seen) => seen,
            Err(error) => {
                block_path(
                    result,
                    path,
                    Code::ReadFailed,
                    format!("{}: could not be read ({error})", path.display()),
                );
                continue;
            }
        };
        if matches!(team_part_in(&record.kind, &seen), TeamPart::Damaged) {
            block_path(
                result,
                path,
                Code::SharedRuleChanged,
                format!(
                    "{}: its team rules were changed by hand, so the file was left as it is",
                    path.display()
                ),
            );
            continue;
        }
        let Some(desired) = without_part(&seen, part) else {
            continue;
        };
        if snapshot_has_credentials(&seen) {
            block_path(
                result,
                path,
                Code::RuleFileCredential,
                credential_note(path),
            );
            continue;
        }
        removals.push(Pending {
            path: path.clone(),
            seen,
            desired,
            kind: Some(Kind::RuleRevocation {
                accessible: BTreeSet::new(),
                team_part: true,
            }),
            allow_link: false,
        });
    }
    removals
}

/// The receipt of a rule file whose team part was taken out, as if it had
/// been delivered without one. An edit of the person's that Wenlan has not
/// seen yet stays an edit, as with any other withdrawn team rule.
pub(super) fn settle_without_part(record: &mut Delivery) {
    let Some(part) = delivered_part(&record.kind).map(str::to_owned) else {
        return;
    };
    let Some(delivered) = without_part(&record.delivered, &part) else {
        return;
    };
    record.delivered = delivered;
    if let Some(observed) = &mut record.observed {
        if let Some(without) = without_part(observed, &part) {
            *observed = without;
        }
    }
    if let Kind::Rule { base, source, .. } = &mut record.kind {
        for field in [base, source] {
            if let Some(own) = taken_out(field, &part) {
                *field = own;
            }
        }
    }
    rule_line_layers::record(&mut record.kind, &record.delivered);
}

/// The team part Wenlan last wrote into a rule file, by its receipt.
fn delivered_part(kind: &Kind) -> Option<&str> {
    let Kind::Rule {
        base,
        authored_ends: Some([_, authored]),
        ..
    } = kind
    else {
        return None;
    };
    base.get(*authored..).and_then(part_of_generated)
}

/// `file` without `part`, its header kept; `None` when there is nothing of
/// the part to take out, or it is not there whole.
fn without_part(file: &Snapshot, part: &str) -> Option<Snapshot> {
    let (raw, body) = (raw_text(file).ok()?, text(file).ok()?);
    let own = taken_out(body, part)?;
    let header = &raw[..raw.len() - body.len()];
    Some(with_bytes(file, format!("{header}{own}").into_bytes()))
}
