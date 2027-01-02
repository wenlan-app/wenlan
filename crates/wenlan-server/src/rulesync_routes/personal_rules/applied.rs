// SPDX-License-Identifier: Apache-2.0
//! Rules Wenlan applies to the person's tools by itself and tells them after,
//! with Undo (UX-SKILL-51, UX-SKILL-52).
//!
//! A line from the person's pages reaches their tools when it passes the
//! evidence bar (`wenlan_core::rule_evidence`), without asking. Each such
//! change is one record on the setup manifest, saved at the same checkpoint
//! as the rules it changed, so the record and the rules never disagree:
//!
//! - the lines are recorded as done by Wenlan, never by the person;
//! - a line the person wrote, confirmed or edited is never removed or
//!   reworded (`wenlan_core::rule_auto::decide`);
//! - while a tool's file needs review the change waits and is retried, and
//!   nothing is written past a held file;
//! - Undo is the person's alone, puts the lines back as they were, and is
//!   remembered, so a later pass does not do the same thing again.

use std::collections::{BTreeMap, BTreeSet};

use wenlan_core::rule_auto::{
    self, AutoCaller, AutoChange, AutoLine, AutoOp, AutoState, AutoTarget,
};
use wenlan_core::rule_evidence::{Evidence, SentenceReads};
use wenlan_core::rulesync_personal::ReadWhenNeeded;
use wenlan_types::personal_rules::{line_diff, PersonalRulePlanChange};
use wenlan_types::rulesync::{
    AppliedChangeFrom, AppliedChangeKind, AppliedChangeLine, AppliedChangeUndone, AppliedChanges,
};

use super::pages::{data_only_setup, page_change_settled};
use super::*;

/// What a plan records with its commit when Wenlan applied it, or the person
/// undid one of Wenlan's.
#[derive(Clone, Serialize, Deserialize)]
pub(in crate::rulesync_routes) struct AutoUpdate {
    /// Wenlan applied the lines itself: their records say `wenlan`.
    pub by_wenlan: bool,
    /// The change came from another of the person's computers
    /// ([`super::library`]): nothing is said here of who made its lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_library: bool,
    /// The change to keep. One with the same id replaces it (a waiting change
    /// that was applied).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record: Option<AutoChange>,
    /// The change the person undid: it is marked, and its texts and
    /// memories are remembered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo: Option<String>,
    /// Normalised texts of the lines Undo left in place (the person's now):
    /// they are not remembered as undone.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub undo_kept: BTreeSet<String>,
}

impl AutoUpdate {
    pub(in crate::rulesync_routes) fn commit(self, manifest: &mut Manifest) {
        if let Some(record) = self.record {
            manifest.auto_changes.retain(|old| old.id != record.id);
            manifest.auto_changes.push(record);
        }
        if let Some(id) = self.undo {
            if let Some(change) = manifest.auto_changes.iter_mut().find(|old| old.id == id) {
                let kept = &self.undo_kept;
                let went = AutoChange {
                    lines: change
                        .lines
                        .iter()
                        .filter(|line| {
                            !kept.contains(&wenlan_core::skill_grow::normalized(&line.text))
                        })
                        .cloned()
                        .collect(),
                    ..change.clone()
                };
                let (texts, memories) = went.remembered();
                change.state = AutoState::Undone;
                // Only the undo of an addition says "do not add this
                // again". Putting back what was taken out remembers
                // nothing: the lines are the person's now.
                if change.op == AutoOp::Add {
                    remember_undone(&mut manifest.auto_undone, texts.into_iter().chain(memories));
                }
            }
        }
        let shared = manifest
            .master
            .shared
            .lines()
            .map(rule_auto::text_of)
            .collect();
        manifest.auto_changes =
            rule_auto::trimmed(std::mem::take(&mut manifest.auto_changes), &shared);
    }
}

/// How a page change differs when Wenlan applies it or the person undoes one.
#[derive(Default)]
pub(in crate::rulesync_routes) struct Extras {
    /// The change moves page rules into shared for the first time.
    pub merge: bool,
    pub auto: Option<AutoUpdate>,
    /// Undo of an addition: the lines it expects to leave in place are
    /// checked again under the rules lock, so a confirm that landed since
    /// the read is never removed.
    pub undo_of_addition: Option<AutoChange>,
}

/// The records of lines Wenlan itself confirmed. Only a line new in this
/// change is touched: one already in shared keeps the record it has.
pub(in crate::rulesync_routes) fn made_by_wenlan(origins: &mut [Option<PersonalRuleOrigin>]) {
    for origin in origins.iter_mut().flatten() {
        if origin.time.is_none() && !origin.kept_shared && !origin.pages.is_empty() {
            origin.confirmer = Some(rule_auto::WENLAN.into());
            for page in &mut origin.pages {
                page.confirmer = rule_auto::WENLAN.into();
            }
        }
    }
}

/// How many of the lines `plan` takes out Wenlan added from a page, with no
/// sign the person wrote them (D37). A line of unknown origin, or one whose
/// text also stands as the person's, is not counted.
fn page_lines_taken_out(manifest: &Manifest, plan: &PersonalRulePlan) -> Result<usize> {
    let mut count = 0;
    for change in &plan.changes {
        let origins = super::origin_lines(manifest, &change.layer, &change.before)?;
        let from_page = |line: &str| {
            change
                .before
                .lines()
                .zip(&origins)
                .filter(|(text, _)| *text == line)
                .all(|(_, origin)| {
                    origin.as_ref().is_some_and(|origin| {
                        origin.author.is_none()
                            && !origin.kept_shared
                            && !origin.pages.is_empty()
                            && origin.pages.iter().all(|page| {
                                page.author.is_none() && page.location.page_id.is_some()
                            })
                    })
                })
        };
        count += wenlan_types::personal_rules::line_diff(&change.before, &change.after)
            .removed
            .iter()
            .filter(|line| from_page(line))
            .count();
    }
    Ok(count)
}

/// Put `auto` on the plan held under `plan_id`, so its commit records it.
pub(in crate::rulesync_routes) fn attach(
    setup: &Setup,
    plan_id: &str,
    auto: AutoUpdate,
) -> Result<()> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    let held = plans.get_mut(plan_id).context(PLAN_GONE)?;
    held.auto = Some(auto);
    save_plans(setup, &plans, &seen)
}

/// Who proposed a line the weekly pass added to a read-when-needed rule.
const WEEKLY_PROPOSER: &str = "Wenlan weekly";

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn tool_name(id: &str) -> String {
    personal_target(id).map_or_else(|| id.to_owned(), |item| item.tool.display_name().to_owned())
}

/// The name the person knows an AI tool by: its display name when `tool` is
/// one of the tools Wenlan writes for (by agent or rules id), else as given.
fn app_name(tool: &str) -> String {
    wenlan_core::rulesync_personal::PERSONAL_TARGETS
        .iter()
        .find(|target| target.agent == tool || target.id == tool)
        .map_or(tool, |target| target.tool.display_name())
        .to_owned()
}

/// What a caller asks Wenlan to apply.
pub(crate) struct AutoRequest {
    pub caller: AutoCaller,
    /// Where the lines go: the shared rules, or one read-when-needed rule
    /// (an addition only).
    pub target: AutoTarget,
    pub op: AutoOp,
    pub lines: Vec<AutoLine>,
    /// Retrying a change that waited: the record to finish.
    pub waiting_id: Option<String>,
    /// The page rules the lines were made from, for an addition.
    pub snapshot: PageRuleSnapshot,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum AutoOutcome {
    /// Written. The id names the record the person can undo.
    Applied { id: String, count: usize },
    /// A tool's file needs review first: kept to retry.
    Waiting { id: String },
    /// Every line was left out (undone before, the person's own, a repeat).
    Nothing,
}

/// A line of an addition that is the person's now (they confirmed or edited
/// it since) stays: Undo takes back only what Wenlan did. Returns the
/// normalised texts that stay, and the lines that go.
fn split_persons(
    manifest: &Manifest,
    change: &AutoChange,
) -> Result<(BTreeSet<String>, Vec<AutoLine>)> {
    let current = target_lines(manifest, &change.target)?;
    let mut kept = BTreeSet::new();
    let mut going = Vec::new();
    for line in &change.lines {
        let key = wenlan_core::skill_grow::normalized(&line.text);
        let persons = current.iter().any(|(text, origin)| {
            rule_auto::text_of(text) == key && rule_auto::origin_is_the_persons(origin.as_ref())
        });
        if persons {
            kept.insert(key);
        } else {
            going.push(line.clone());
        }
    }
    Ok((kept, going))
}

/// Under the rules lock: the lines Undo meant to leave are still the ones
/// that stay. A confirm that landed since the read is refused, not removed.
pub(super) fn recheck_undo(
    manifest: &Manifest,
    change: &AutoChange,
    auto: Option<&AutoUpdate>,
) -> Result<()> {
    let (kept, _) = split_persons(manifest, change)?;
    let expected = auto.map(|auto| &auto.undo_kept);
    ensure!(
        expected == Some(&kept),
        "Your rules changed while this was being undone. Try Undo again."
    );
    Ok(())
}

/// The shared rules with each line's record.
fn shared_lines(manifest: &Manifest) -> Result<Vec<(String, Option<PersonalRuleOrigin>)>> {
    let shared = &manifest.master.shared;
    let origins = origin_lines(manifest, &PersonalRuleLayer::Shared, shared)?;
    Ok(shared
        .split_inclusive('\n')
        .map(str::to_owned)
        .zip(origins)
        .collect())
}

/// The lines of the rules a change went to, each with its record.
fn target_lines(
    manifest: &Manifest,
    target: &AutoTarget,
) -> Result<Vec<(String, Option<PersonalRuleOrigin>)>> {
    let AutoTarget::ReadWhenNeeded { name } = target else {
        return shared_lines(manifest);
    };
    let Some(item) = manifest.master.read_when_needed.get(name) else {
        return Ok(Vec::new());
    };
    let layer = PersonalRuleLayer::ReadWhenNeeded { name: name.clone() };
    let document = item.document();
    let origins = origin_lines(manifest, &layer, &document)?;
    Ok(document
        .split_inclusive('\n')
        .map(str::to_owned)
        .zip(origins)
        .collect())
}

/// Whether Wenlan should hold a change back now: a write is pending, or a
/// tool's rule file waits for the person's review.
fn must_wait(manifest: &Manifest, op_after_move: bool) -> bool {
    settled(manifest).is_err() || (op_after_move && page_change_settled(manifest).is_err())
}

fn waits_for_review(error: &anyhow::Error) -> bool {
    error.is::<NeedsReviewFirst>() || error.to_string() == refusal::SETUP_WRITE_PENDING
}

/// The read-when-needed rule `item` (made when it is not there yet) with
/// `lines` added as bullets. `None` when the rule would pass its size limit.
fn with_lessons(
    item: Option<&ReadWhenNeeded>,
    name: &str,
    lines: &[AutoLine],
) -> Result<Option<ReadWhenNeeded>> {
    let mut item = match item {
        Some(item) => item.clone(),
        None => ReadWhenNeeded {
            when: wenlan_core::weekly_retro::when_to_read(name)
                .context("Wenlan does not know when to read this rule.")?
                .to_owned(),
            body: String::new(),
            only: BTreeSet::new(),
        },
    };
    if !item.body.is_empty() && !item.body.ends_with('\n') {
        item.body.push('\n');
    }
    for line in lines {
        item.body.push_str(&format!("- {}\n", line.text.trim()));
    }
    Ok(
        (item.body.len() <= wenlan_core::rulesync_personal::READ_WHEN_NEEDED_BODY_MAX)
            .then_some(item),
    )
}

impl Setup {
    /// End a waiting change that has become moot.
    fn drop_waiting(&self, id: &str) -> Result<()> {
        let _lock = self.lock()?;
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        manifest.auto_changes.retain(|change| change.id != id);
        self.save(&manifest)
    }

    /// Keep `auto` at the manifest's next save, under the rules lock the
    /// caller already holds.
    pub(super) fn record_auto(&self, auto: AutoUpdate) -> Result<()> {
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        auto.commit(&mut manifest);
        self.save(&manifest)
    }

    /// Apply `request` by Wenlan, or keep it waiting. Holds the rules lock.
    pub(crate) fn apply_by_wenlan_blocking(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        request: AutoRequest,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<AutoOutcome> {
        if super::library::left_to_main() {
            // The library's main computer does this, and its rules come here.
            if let Some(id) = &request.waiting_id {
                self.drop_waiting(id)?;
            }
            return Ok(AutoOutcome::Nothing);
        }
        if matches!(request.target, AutoTarget::ReadWhenNeeded { .. }) {
            return self.apply_to_item_blocking(generated, request, render);
        }
        let AutoRequest {
            caller,
            op,
            lines,
            waiting_id,
            snapshot,
            ..
        } = request;
        let manifest = {
            let _lock = self.lock()?;
            self.load_if_present()?.unwrap_or_else(empty_manifest)
        };
        let merged = manifest.page_rules == PageRulesState::Merged;
        let decisions =
            rule_auto::decide(&lines, &shared_lines(&manifest)?, &manifest.auto_undone, op);
        let going = rule_auto::going(&decisions);
        if going.is_empty() {
            // Nothing to write; a waiting change that is moot just ends.
            if let Some(id) = waiting_id {
                let _lock = self.lock()?;
                let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
                manifest.auto_changes.retain(|change| change.id != id);
                self.save(&manifest)?;
            }
            return Ok(AutoOutcome::Nothing);
        }
        let id = waiting_id.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let mut change = AutoChange {
            id: id.clone(),
            at: now(),
            caller,
            op,
            target: AutoTarget::Shared,
            lines: going.clone(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        };
        let keep_waiting = |setup: &Setup, change: &AutoChange| -> Result<AutoOutcome> {
            let mut waiting = change.clone();
            waiting.state = AutoState::Waiting;
            let _lock = setup.lock()?;
            setup.record_auto(AutoUpdate {
                by_wenlan: true,
                from_library: false,
                record: Some(waiting),
                undo: None,
                undo_kept: BTreeSet::new(),
            })?;
            Ok(AutoOutcome::Waiting {
                id: change.id.clone(),
            })
        };
        // Nothing can be changed in shared before the page rules have moved:
        // until then every line reaches the tools through the generated part.
        if !merged {
            return Ok(AutoOutcome::Nothing);
        }
        if must_wait(&manifest, merged) {
            return keep_waiting(self, &change);
        }
        let kept: BTreeSet<String> = going
            .iter()
            .map(|line| wenlan_core::skill_grow::normalized(&line.text))
            .collect();
        let mut snapshot = snapshot;
        let remove = match op {
            AutoOp::Add => {
                snapshot
                    .rules
                    .retain(|rule| kept.contains(&wenlan_core::skill_grow::normalized(&rule.text)));
                BTreeSet::new()
            }
            AutoOp::Remove => {
                snapshot = PageRuleSnapshot::default();
                going
                    .iter()
                    .filter_map(|line| line.rule_id.clone())
                    .collect()
            }
        };
        let outcome = self.change_page_rules_as(
            generated,
            PageChange {
                snapshot,
                remove,
                confirmed: true,
                proposer: Some(PAGES_PROPOSER.into()),
            },
            Extras {
                merge: false,
                auto: Some(AutoUpdate {
                    by_wenlan: true,
                    from_library: false,
                    record: Some(change.clone()),
                    undo: None,
                    undo_kept: BTreeSet::new(),
                }),
                ..Default::default()
            },
            render,
        );
        match outcome {
            Ok(outcome) => {
                change.skipped_tools = outcome
                    .skipped_tools
                    .iter()
                    .map(|skipped| tool_name(&skipped.tool))
                    .collect();
                if !change.skipped_tools.is_empty() {
                    let _lock = self.lock()?;
                    self.record_auto(AutoUpdate {
                        by_wenlan: true,
                        from_library: false,
                        record: Some(change.clone()),
                        undo: None,
                        undo_kept: BTreeSet::new(),
                    })?;
                }
                Ok(AutoOutcome::Applied {
                    id,
                    count: going.len(),
                })
            }
            Err(error) if waits_for_review(&error) => keep_waiting(self, &change),
            Err(error) => Err(error),
        }
    }

    /// Add lines to a read-when-needed rule by Wenlan, or keep them waiting
    /// (UX-SKILL-54). The same promises as for shared rules: the lines are
    /// recorded as Wenlan's, a line the person's own line covers adds
    /// nothing, and what the person undid is not added again. The rule is
    /// created when it is not there yet; lines the person wrote in it stay.
    fn apply_to_item_blocking(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        request: AutoRequest,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<AutoOutcome> {
        let AutoRequest {
            caller,
            target,
            op,
            lines,
            waiting_id,
            ..
        } = request;
        let AutoTarget::ReadWhenNeeded { name } = target.clone() else {
            bail!("This is not a read-when-needed rule.");
        };
        ensure!(
            op == AutoOp::Add,
            "Wenlan only adds lines to a read-when-needed rule by itself."
        );
        let manifest = {
            let _lock = self.lock()?;
            self.load_if_present()?.unwrap_or_else(empty_manifest)
        };
        if !manifest.adopted || manifest.settings_only {
            return Ok(AutoOutcome::Nothing);
        }
        let decisions = rule_auto::decide(
            &lines,
            &target_lines(&manifest, &target)?,
            &manifest.auto_undone,
            op,
        );
        let going = rule_auto::going(&decisions);
        if going.is_empty() {
            if let Some(id) = waiting_id {
                self.drop_waiting(&id)?;
            }
            return Ok(AutoOutcome::Nothing);
        }
        // A full rule takes no more: skipped quietly, so the pass still
        // counts as done and the preferences are not held up by it.
        if with_lessons(manifest.master.read_when_needed.get(&name), &name, &going)?.is_none() {
            tracing::debug!(rule = %name, "[rules] the lessons rule is full; no lesson is added");
            if let Some(id) = waiting_id {
                self.drop_waiting(&id)?;
            }
            return Ok(AutoOutcome::Nothing);
        }
        let id = waiting_id.unwrap_or_else(|| Uuid::new_v4().simple().to_string());
        let mut change = AutoChange {
            id: id.clone(),
            at: now(),
            caller,
            op,
            target: target.clone(),
            lines: going.clone(),
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        };
        if must_wait(&manifest, false) {
            let mut waiting = change.clone();
            waiting.state = AutoState::Waiting;
            let _lock = self.lock()?;
            self.record_auto(AutoUpdate {
                by_wenlan: true,
                from_library: false,
                record: Some(waiting),
                undo: None,
                undo_kept: BTreeSet::new(),
            })?;
            return Ok(AutoOutcome::Waiting { id });
        }
        // The rule is read again under the rules lock, so a person's edit
        // since the read above is kept, not overwritten.
        let rebuild = |manifest: &Manifest| -> Result<Option<PersonalRuleEdit>> {
            let again = rule_auto::going(&rule_auto::decide(
                &lines,
                &target_lines(manifest, &target)?,
                &manifest.auto_undone,
                op,
            ));
            ensure!(
                again == going,
                "Your rules changed while this was being added. It will be tried again."
            );
            let Some(item) =
                with_lessons(manifest.master.read_when_needed.get(&name), &name, &going)?
            else {
                bail!("The lessons rule is full now. It will be tried again.");
            };
            Ok(Some(PersonalRuleEdit {
                layer: PersonalRuleLayer::ReadWhenNeeded { name: name.clone() },
                text: item.document(),
                remove: false,
            }))
        };
        let outcome = self.change_rule_item_as(
            generated,
            rebuild,
            Extras {
                auto: Some(AutoUpdate {
                    by_wenlan: true,
                    from_library: false,
                    record: Some(change.clone()),
                    undo: None,
                    undo_kept: BTreeSet::new(),
                }),
                ..Default::default()
            },
            render,
        );
        match outcome {
            Ok(outcome) => {
                change.skipped_tools = outcome
                    .skipped_tools
                    .iter()
                    .map(|skipped| tool_name(&skipped.tool))
                    .collect();
                if !change.skipped_tools.is_empty() {
                    let _lock = self.lock()?;
                    self.record_auto(AutoUpdate {
                        by_wenlan: true,
                        from_library: false,
                        record: Some(change.clone()),
                        undo: None,
                        undo_kept: BTreeSet::new(),
                    })?;
                }
                Ok(AutoOutcome::Applied {
                    id,
                    count: going.len(),
                })
            }
            Err(error) if waits_for_review(&error) => {
                change.state = AutoState::Waiting;
                let _lock = self.lock()?;
                self.record_auto(AutoUpdate {
                    by_wenlan: true,
                    from_library: false,
                    record: Some(change),
                    undo: None,
                    undo_kept: BTreeSet::new(),
                })?;
                Ok(AutoOutcome::Waiting { id })
            }
            Err(error) => Err(error),
        }
    }

    /// One edit to a read-when-needed rule, when Wenlan applies it itself or
    /// the person undoes one of Wenlan's (`extras`). The edit goes through the
    /// same plan every rule change does, so the history, the records and the
    /// tool files stay in step. `edit` builds the whole new text from the
    /// rules as they are under the lock, so a person's edit made since the
    /// caller's read is never overwritten; `None` means nothing would change,
    /// and the record is kept without a write.
    fn change_rule_item_as(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        edit: impl FnOnce(&Manifest) -> Result<Option<PersonalRuleEdit>>,
        extras: Extras,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PageRuleOutcome> {
        let by_wenlan = extras.auto.as_ref().is_some_and(|auto| auto.by_wenlan);
        let _lock = self.lock()?;
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        if let Some(change) = &extras.undo_of_addition {
            recheck_undo(&manifest, change, extras.auto.as_ref())?;
        }
        let Some(edit) = edit(&manifest)? else {
            if let Some(auto) = extras.auto {
                self.record_auto(auto)?;
            }
            return Ok(PageRuleOutcome::default());
        };
        let edits = vec![edit];
        let prepared = self.prepare_plan(
            &manifest,
            PlanEdits {
                edits: &edits,
                pages: None,
                restore: None,
                skip_also: false,
                by_wenlan,
            },
            generated,
            by_wenlan.then(|| WEEKLY_PROPOSER.to_owned()),
            render,
        )?;
        if prepared.plan.changes.is_empty() {
            if let Some(auto) = extras.auto {
                self.record_auto(auto)?;
            }
            return Ok(PageRuleOutcome::default());
        }
        let plan = remember_plan(self, prepared, edits, None, None, true)?;
        if let Some(auto) = extras.auto.clone() {
            attach(self, &plan.id, auto)?;
        }
        let held = find_plan(self, &plan.id, false)?;
        let result = self.commit_rule_plan(&held, generated, Answer::default(), render);
        self.settle_plan(&plan.id, false, result)?;
        Ok(PageRuleOutcome {
            plan_id: None,
            skipped_tools: held.response.skipped_after(true),
        })
    }

    /// The person takes back a change Wenlan made.
    pub(crate) fn undo_applied_blocking(
        &self,
        id: &str,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<AppliedChangeUndone> {
        let manifest = {
            let _lock = self.lock()?;
            self.load_if_present()?.unwrap_or_else(empty_manifest)
        };
        let change = manifest
            .auto_changes
            .iter()
            .find(|change| change.id == id)
            .cloned()
            .context("Wenlan has no change like that to undo.")?;
        ensure!(
            change.state != AutoState::Undone,
            "That change was already undone."
        );
        let mut done = AppliedChangeUndone {
            id: change.id.clone(),
            kind: kind_of(&change),
            count: change.lines.len(),
            kept: 0,
            waiting: change.state == AutoState::Waiting,
        };
        let mut undo = AutoUpdate {
            by_wenlan: false,
            from_library: false,
            record: None,
            undo: Some(change.id.clone()),
            undo_kept: BTreeSet::new(),
        };
        if change.state == AutoState::Waiting {
            // Nothing was written yet: it only must not come back.
            let _lock = self.lock()?;
            self.record_auto(undo)?;
            return Ok(done);
        }
        if change.target == AutoTarget::SpaceLines {
            // Lines kept off the tools only ever sat on their Spaces' pages:
            // Undo lifts the hold and nothing else moves.
            let _lock = self.lock()?;
            self.record_auto(undo)?;
            return Ok(done);
        }
        if let AutoTarget::AiRules { card, layers, .. } = &change.target {
            self.undo_ai_rules(layers, undo, generated, render)?;
            // After the rules lock is released: the web suggestion that
            // filed this change reads as turned down, so it is not shown as
            // still taken.
            super::super::web_suggestions::settle_undone(self, card);
            return Ok(done);
        }
        if let AutoTarget::ReadWhenNeeded { name } = change.target.clone() {
            ensure!(
                change.op == AutoOp::Add,
                "Wenlan only adds lines to a read-when-needed rule by itself."
            );
            let (kept, going) = split_persons(&manifest, &change)?;
            done.kept = kept.len();
            done.count = going.len();
            undo.undo_kept = kept;
            if !manifest.master.read_when_needed.contains_key(&name) {
                // The rule is gone already: nothing to take out, and the
                // lines must still not come back.
                let _lock = self.lock()?;
                self.record_auto(undo)?;
                return Ok(done);
            }
            let leaving: BTreeSet<String> = going
                .iter()
                .map(|line| wenlan_core::skill_grow::normalized(&line.text))
                .collect();
            // Built under the rules lock from the rule as it is then.
            let rebuild = |manifest: &Manifest| -> Result<Option<PersonalRuleEdit>> {
                let Some(item) = manifest.master.read_when_needed.get(&name) else {
                    return Ok(None);
                };
                let body: String = item
                    .body
                    .split_inclusive('\n')
                    .filter(|line| !leaving.contains(&rule_auto::text_of(line)))
                    .collect();
                if body == item.body {
                    // Its line is gone or edited already: nothing to write.
                    return Ok(None);
                }
                let layer = PersonalRuleLayer::ReadWhenNeeded { name: name.clone() };
                if !body.trim().is_empty() {
                    return Ok(Some(PersonalRuleEdit {
                        layer,
                        text: ReadWhenNeeded {
                            body,
                            ..item.clone()
                        }
                        .document(),
                        remove: false,
                    }));
                }
                // No line is left. Its When and Only lines only said when to
                // read lines that are now gone, so the rule goes, even if the
                // person changed them: keeping an empty rule is not possible,
                // and refusing would let the lesson come back next week.
                Ok(Some(PersonalRuleEdit {
                    layer,
                    text: String::new(),
                    remove: true,
                }))
            };
            self.change_rule_item_as(
                generated,
                rebuild,
                Extras {
                    auto: Some(undo),
                    undo_of_addition: Some(change.clone()),
                    ..Default::default()
                },
                render,
            )?;
            return Ok(done);
        }
        let (snapshot, remove) = match change.op {
            // The inverse of an addition takes its lines out of shared; the
            // inverse of a removal puts them back.
            AutoOp::Add => {
                let (kept, going) = split_persons(&manifest, &change)?;
                done.kept = kept.len();
                done.count = going.len();
                undo.undo_kept = kept;
                (
                    PageRuleSnapshot::default(),
                    going
                        .iter()
                        .filter_map(|line| line.rule_id.clone())
                        .collect(),
                )
            }
            AutoOp::Remove => {
                let shared: BTreeSet<String> = manifest
                    .master
                    .shared
                    .lines()
                    .map(rule_auto::text_of)
                    .collect();
                let missing: Vec<_> = change
                    .lines
                    .iter()
                    .filter(|line| {
                        !shared.contains(&wenlan_core::skill_grow::normalized(&line.text))
                    })
                    .collect();
                done.count = missing.len();
                if missing.is_empty() {
                    let _lock = self.lock()?;
                    self.record_auto(undo)?;
                    return Ok(done);
                }
                (
                    PageRuleSnapshot {
                        rules: missing.into_iter().map(page_rule_of).collect(),
                        ..Default::default()
                    },
                    BTreeSet::new(),
                )
            }
        };
        self.change_page_rules_as(
            generated,
            PageChange {
                snapshot,
                remove,
                confirmed: true,
                proposer: Some(PAGES_PROPOSER.into()),
            },
            Extras {
                merge: false,
                auto: Some(undo),
                undo_of_addition: (change.op == AutoOp::Add).then(|| change.clone()),
            },
            render,
        )?;
        Ok(done)
    }

    /// Keep lines of Spaces' rules pages off the tools because nothing shows
    /// they are the person's, as one change with one Undo: lines join the
    /// change still shown, if there is one. False when there is no adopted
    /// setup to hold the record, so the caller keeps the lines off the page.
    pub(crate) fn hold_back_blocking(&self, lines: Vec<AutoLine>) -> Result<bool> {
        let _lock = self.lock()?;
        let Some(manifest) = self.load_if_present()? else {
            return Ok(false);
        };
        if !manifest.adopted || manifest.settings_only {
            return Ok(false);
        }
        let at = now();
        let mut record = manifest
            .auto_changes
            .iter()
            .find(|change| change.target == AutoTarget::SpaceLines && change.shown(at))
            .cloned()
            .unwrap_or_else(|| AutoChange {
                id: Uuid::new_v4().simple().to_string(),
                at,
                caller: AutoCaller::SpaceNight,
                op: AutoOp::Remove,
                target: AutoTarget::SpaceLines,
                lines: Vec::new(),
                state: AutoState::Applied,
                said_yes: false,
                skipped_tools: Vec::new(),
            });
        for line in lines {
            let key = wenlan_core::skill_grow::normalized(&line.text);
            if !record.lines.iter().any(|old| {
                old.page_id == line.page_id && wenlan_core::skill_grow::normalized(&old.text) == key
            }) {
                record.lines.push(line);
            }
        }
        record.at = at;
        self.record_auto(AutoUpdate {
            by_wenlan: true,
            from_library: false,
            record: Some(record),
            undo: None,
            undo_kept: BTreeSet::new(),
        })?;
        Ok(true)
    }

    /// The Space lines kept off the tools right now: the page each was taken
    /// from and its normalised text, so the same sentence on another page,
    /// whose evidence passes, is not held with it.
    pub(crate) fn held_back_lines(&self) -> Result<BTreeSet<(String, String)>> {
        Ok(self
            .load_if_present()?
            .map(|manifest| {
                manifest
                    .auto_changes
                    .iter()
                    .filter(|change| {
                        change.target == AutoTarget::SpaceLines
                            && change.state == AutoState::Applied
                    })
                    .flat_map(|change| change.lines.iter())
                    .map(|line| {
                        (
                            line.page_id.clone().unwrap_or_default(),
                            wenlan_core::skill_grow::normalized(&line.text),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default())
    }

    /// The first move of page rules into shared when no line needs
    /// writing, with the record of what was left out. Also drops every held
    /// offer of the move: the one question it asked is gone.
    pub(crate) fn mark_merged_by_wenlan(&self, record: Option<AutoChange>) -> Result<()> {
        let _lock = self.lock()?;
        self.mark_merged_locked(record)
    }

    /// [`Self::mark_merged_by_wenlan`] under the rules lock the caller holds.
    pub(super) fn mark_merged_locked(&self, record: Option<AutoChange>) -> Result<()> {
        let mut manifest = self.load_if_present()?.unwrap_or_else(|| {
            let mut manifest = empty_manifest();
            manifest.settings_only = true;
            manifest
        });
        settled(&manifest)?;
        manifest.page_rules = PageRulesState::Merged;
        if let Some(record) = record {
            AutoUpdate {
                by_wenlan: true,
                from_library: false,
                record: Some(record),
                undo: None,
                undo_kept: BTreeSet::new(),
            }
            .commit(&mut manifest);
        }
        self.save(&manifest)?;
        drop_merge_offers(self)
    }
}

/// Every held offer of the page move leaves: it was answered by the move.
pub(in crate::rulesync_routes) fn drop_merge_offers(setup: &Setup) -> Result<()> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    let before = plans.len();
    plans.retain(|_, plan| !plan.pages.as_ref().is_some_and(PagePlan::is_merge));
    if plans.len() != before {
        save_plans(setup, &plans, &seen)?;
    }
    Ok(())
}

/// The most of the person's lines an AI tool's change may take out without
/// asking them first (Qi-Xuan, 2026-12-27). More than this waits.
const TAKE_OUT_UNASKED: usize = 5;

/// What happened to a change an AI tool proposed, once Wenlan has looked at it.
#[derive(Debug)]
pub(crate) enum AiPlanOutcome {
    /// It went on. `id` names the change for Undo.
    /// `took_out` is the person's lines it took out, told word for word.
    Applied {
        id: String,
        tools: Vec<String>,
        took_out: Vec<String>,
    },
    /// It waits for the person, for this reason (one plain sentence).
    Waits(String),
    /// The person undid or declined this same change (`same_text`) or a line
    /// of it before. It is not put on again: it waits as a card, except that
    /// the web path refuses the very same text.
    Declined { same_text: bool },
}

impl AiPlanOutcome {
    /// The one plain line the AI tool and the app are told. A surface that
    /// carries an Undo receipt adds its own command from that receipt.
    pub(crate) fn told(&self) -> String {
        let command = wenlan_types::rulesync::TO_REVIEW_COMMAND;
        match self {
            Self::Applied {
                tools, took_out, ..
            } => {
                let reached = match tools.len() {
                    0 => String::new(),
                    1 => " in 1 tool".into(),
                    n => format!(" in {n} tools"),
                };
                let gone = if took_out.is_empty() {
                    String::new()
                } else {
                    format!(" Took out: \"{}\".", took_out.join("\", \""))
                };
                format!(
                    "Changed your rules{reached}.{gone} The person can undo it on the Rules page."
                )
            }
            Self::Waits(why) => format!(
                "This waits for the person: {why} They can answer it on the Rules page or with `{command}`."
            ),
            Self::Declined { .. } => format!(
                "This waits for the person: the person undid or declined this same change before. They can answer it on the Rules page or with `{command}`."
            ),
        }
    }

    /// [`Self::told`] for an answer with no receipt to carry the Undo line.
    pub(crate) fn told_with_undo(&self) -> String {
        match self {
            Self::Applied { id, .. } => format!(
                "{} Or with `wenlan undo {}`.",
                self.told(),
                wenlan_types::undo::undo_code("rules", id, 0)
            ),
            _ => self.told(),
        }
    }
}

pub(super) const NEW_ORDER: &str = "Your rules were put in a new order.";

pub(super) fn layer_text(master: &PersonalMaster, layer: &PersonalRuleLayer) -> String {
    match layer {
        PersonalRuleLayer::Shared => master.shared.clone(),
        PersonalRuleLayer::Tool { tool } => master.overlays.get(tool).cloned().unwrap_or_default(),
        PersonalRuleLayer::ReadWhenNeeded { name } => master
            .read_when_needed
            .get(name)
            .map(ReadWhenNeeded::document)
            .unwrap_or_default(),
    }
}

/// A hash of the texts a plan would leave, so a change the person undid is
/// not applied again.
pub(super) fn ai_change_hash(plan: &PersonalRulePlan) -> String {
    let mut digest = Sha256::new();
    for change in &plan.changes {
        digest.update(format!("{:?}\u{0}{}\u{0}", change.layer, change.after));
    }
    hex::encode(digest.finalize())[..16].to_owned()
}

/// Each line a plan puts in, takes out or moves, one
/// hash each, so a line the
/// person undid or declined asks again whatever else changed in the rules
/// since, or comes with it (the whole text no longer reads the same then).
/// A reworded line counts as one out and one in: which old line a new one is
/// paired with depends on the lines around them. A line without words (a
/// divider, a code fence) says nothing about which change it was.
fn ai_line_hashes(plan: &PersonalRulePlan) -> BTreeSet<String> {
    let mut hashes = BTreeSet::new();
    for change in &plan.changes {
        let diff = line_diff(&change.before, &change.after);
        let (was, now): (Vec<_>, Vec<_>) = diff.replaced.iter().cloned().unzip();
        let put_in = diff.added.iter().chain(&now).map(|line| ('+', line));
        let taken_out = diff.removed.iter().chain(&was).map(|line| ('-', line));
        let moved = reordered(&change.before, &change.after);
        let moved = moved.iter().map(|line| ('~', line));
        for (way, line) in put_in.chain(taken_out).chain(moved) {
            if line.chars().any(char::is_alphanumeric) {
                hashes.insert(short_hash(&(&change.layer, way, line.trim())));
            }
        }
    }
    hashes
}

/// The lines both texts have whose order against another such line changed.
/// Which of two lines "moved" past the other can't be told, so it is both.
fn reordered(before: &str, after: &str) -> Vec<String> {
    let lines = |text: &str| -> Vec<String> {
        let lines = text.lines().map(|line| line.trim().to_owned());
        lines.filter(|line| !line.is_empty()).collect()
    };
    let mut places: BTreeMap<String, std::collections::VecDeque<usize>> = BTreeMap::new();
    for (at, line) in lines(after).into_iter().enumerate() {
        places.entry(line).or_default().push_back(at);
    }
    let kept: Vec<(String, usize)> = lines(before)
        .into_iter()
        .filter_map(|line| {
            let at = places.get_mut(&line)?.pop_front()?;
            Some((line, at))
        })
        .collect();
    let mut out: BTreeSet<&String> = BTreeSet::new();
    let mut furthest = 0;
    for (line, at) in &kept {
        if *at < furthest {
            out.insert(line);
        }
        furthest = furthest.max(*at);
    }
    let mut nearest = usize::MAX;
    for (line, at) in kept.iter().rev() {
        if *at > nearest {
            out.insert(line);
        }
        nearest = nearest.min(*at);
    }
    out.into_iter().cloned().collect()
}

fn short_hash(of: &impl std::fmt::Debug) -> String {
    hex::encode(Sha256::digest(format!("{of:?}")))[..16].to_owned()
}

/// The whole text a change leaves, then each line it touches: what is kept of
/// a change the person undid or declined, and what a new one is checked
/// against.
fn ai_memories(plan: &PersonalRulePlan) -> Vec<String> {
    std::iter::once(ai_change_hash(plan))
        .chain(ai_line_hashes(plan))
        .map(|hash| format!("{}{hash}", rule_auto::AI_RULES_MEMORY))
        .collect()
}

/// How many of the person's "no"s are kept; saved rules holding far more
/// (`validate_personal_metadata`) could not be read at all.
const MOST_REMEMBERED: usize = 15_000;

/// Remember what the person undid or declined. When the list is full, what
/// is remembered of AI tools' changes makes room, never the rest.
pub(super) fn remember_undone(
    undone: &mut BTreeSet<String>,
    new: impl IntoIterator<Item = String>,
) {
    // The whole text comes first, so a change of many thousand lines still
    // fits, remembered by it.
    let new: BTreeSet<String> = new.into_iter().take(MOST_REMEMBERED / 3).collect();
    let mut over = undone.union(&new).count().saturating_sub(MOST_REMEMBERED);
    undone.retain(|entry| {
        let goes =
            over > 0 && entry.starts_with(rule_auto::AI_RULES_MEMORY) && !new.contains(entry);
        over -= usize::from(goes);
        !goes
    });
    undone.extend(new);
}

/// The lines a plan put in: new lines and the new side of reworded ones,
/// as written (edges included, so hidden characters there still show).
fn put_in_lines(plan: &PersonalRulePlan) -> Vec<String> {
    let mut put_in = Vec::new();
    for change in &plan.changes {
        let diff = line_diff(&change.before, &change.after);
        put_in.extend(diff.added);
        put_in.extend(diff.replaced.into_iter().map(|(_, new)| new));
    }
    put_in
}

/// The person's lines a plan takes out for good, as they read.
fn took_out_lines(plan: &PersonalRulePlan) -> Vec<String> {
    plan.changes
        .iter()
        .flat_map(|change| line_diff(&change.before, &change.after).removed)
        .map(|line| line.trim().to_owned())
        .collect()
}

/// Whether taking lines out changes what a kept rule applies to: a heading,
/// a line that opens a list or a parent item goes, and "Skip review." under
/// "Only in staging" becomes a rule for everything. So does a heading or an
/// opening line that turns into a rule. When Wenlan cannot tell, the person decides.
fn turns_other_rules(plan: &PersonalRulePlan) -> bool {
    let heading = |line: &str| line.trim_start().starts_with('#');
    let opens = |line: &String| heading(line) || line.trim_end().ends_with([':', '：']);
    plan.changes.iter().any(|change| {
        let diff = line_diff(&change.before, &change.after);
        diff.removed.iter().any(opens)
            || diff
                .replaced
                .iter()
                .any(|(was, now)| opens(was) && !opens(now) || heading(was) && !heading(now))
            || (!diff.removed.is_empty()
                && !wenlan_types::personal_rules::keeps_places(&change.before, &change.after))
    })
}

/// Whether a read-when-needed rule kept to some AI tools would reach more of
/// them: its `Only:` line goes, names another tool, or became plain text. Who
/// a rule is for is the person's to say. A text that cannot be read counts.
fn reaches_more_tools(plan: &PersonalRulePlan) -> bool {
    plan.changes.iter().any(|change| {
        if !matches!(change.layer, PersonalRuleLayer::ReadWhenNeeded { .. })
            || change.before.is_empty()
            || change.after.is_empty()
        {
            return false;
        }
        match (
            ReadWhenNeeded::parse_document(&change.before),
            ReadWhenNeeded::parse_document(&change.after),
        ) {
            (Ok(before), Ok(after)) => {
                !before.only.is_empty()
                    && (after.only.is_empty() || !after.only.is_subset(&before.only))
            }
            _ => true,
        }
    })
}

/// The limit a change takes out of the person's rules, in their words
/// (UX-ASK-1). All sets of rules are read together: a rule moved between them
/// is no change.
fn limit_taken_out(plan: &PersonalRulePlan) -> Option<String> {
    use wenlan_core::loosens::{limit_line_gone, Loosened};
    let side = |text: fn(&PersonalRulePlanChange) -> &str| {
        let all: Vec<&str> = plan.changes.iter().map(text).collect();
        all.join("\n\n")
    };
    match limit_line_gone(&side(|one| &one.before), &side(|one| &one.after))? {
        Loosened::Drops(line) => Some(
            line.trim_start_matches(['-', '*', '+', ' '])
                .trim_end()
                .into(),
        ),
        _ => None,
    }
}

/// Whether a layer keeps none of the lines it had: most likely an AI tool that
/// sent only its new rule instead of the whole text.
fn keeps_nothing(plan: &PersonalRulePlan) -> bool {
    plan.changes.iter().any(|change| {
        let had = change.before.lines().filter(|line| !line.trim().is_empty());
        let gone = line_diff(&change.before, &change.after).removed.len();
        gone > 0 && gone == had.count()
    })
}

/// The most lines one kept change may hold (`validate_personal_metadata`).
pub(super) const MOST_LINES_KEPT: usize = 2_000;

/// What a reader can't see in a line, or what can move a terminal's cursor.
/// A tab is a plain part of a rule.
fn hidden(c: char) -> bool {
    wenlan_core::skill_registry::is_invisible(c) || (c.is_control() && c != '\t')
}

/// Stands in for the lines of a change that only took lines out, whose words
/// `told_texts` shows and no line of the change stores.
const TOOK_OUT_ONLY: &str = "Lines were taken out of your rules.";

/// The lines a change put in, for the result line. The lines it reworded or
/// took out are shown by `told_texts`, not stored as lines.
fn changed_lines(plan: &PersonalRulePlan) -> Vec<String> {
    let mut put_in: Vec<String> = put_in_lines(plan)
        .into_iter()
        .map(|line| line.trim().to_owned())
        .collect();
    if put_in.is_empty() {
        let what = if plan.lines_taken_out() > 0 {
            TOOK_OUT_ONLY
        } else {
            NEW_ORDER
        };
        put_in.push(what.into());
    }
    put_in
}

/// The result line's texts: each reworded line with what it was, and each
/// line taken out.
fn told_texts(change: &AutoChange) -> Vec<String> {
    let mut took_out = Vec::new();
    let mut was: BTreeMap<String, String> = BTreeMap::new();
    if let AutoTarget::AiRules { layers, .. } = &change.target {
        for layer in layers {
            let diff = line_diff(&layer.before, &layer.after);
            for (old, new) in diff.replaced {
                was.insert(new.trim().to_owned(), old.trim().to_owned());
            }
            took_out.extend(
                diff.removed
                    .iter()
                    .map(|line| format!("Took out: {}", line.trim())),
            );
        }
    }
    change
        .lines
        .iter()
        .filter(|line| took_out.is_empty() || line.text != TOOK_OUT_ONLY)
        .map(|line| match was.get(line.text.trim()) {
            Some(old) => format!("{} (was: {old})", line.text),
            None => line.text.clone(),
        })
        .chain(took_out.iter().cloned())
        .collect()
}

/// The record of an AI tool's change to the rules, which its Undo reads.
fn ai_change(plan: &PersonalRulePlan, app: Option<&str>, memories: Vec<String>) -> AutoChange {
    let mut lines: Vec<AutoLine> = changed_lines(plan).into_iter().map(auto_line_of).collect();
    lines[0].memory_ids = memories;
    AutoChange {
        id: Uuid::new_v4().simple().to_string(),
        at: now(),
        caller: AutoCaller::AiTool,
        op: AutoOp::Add,
        target: AutoTarget::AiRules {
            app: app.map(app_name).unwrap_or_default(),
            card: plan.id.clone(),
            layers: plan
                .changes
                .iter()
                .map(|change| rule_auto::AiLayerChange {
                    layer: change.layer.clone(),
                    before: change.before.clone(),
                    after: change.after.clone(),
                })
                .collect(),
        },
        lines,
        state: AutoState::Applied,
        said_yes: false,
        skipped_tools: Vec::new(),
    }
}

/// The same record for an AI tool's change the person said yes to, so it has
/// an Undo as well. The lines stay the person's. None for what the person
/// proposed, pages and history restores have ways back of their own, a
/// change that also settled a tool's file is more than its text, and one that
/// also reached a team's copies would come back only here.
pub(super) fn approved_change(
    held: &HeldPlan,
    answer: &Answer,
    hosts_a_team: bool,
) -> Option<AutoUpdate> {
    let plan = &held.response;
    let from_ai = plan.proposer.is_some() || answer.via.is_some();
    (from_ai
        && !(hosts_a_team && answer.changes_team())
        && held.pages.is_none()
        && held.restore.is_none()
        && plan.also_does.is_empty()
        && !plan.changes.is_empty()
        && put_in_lines(plan).len() <= MOST_LINES_KEPT)
        .then(|| AutoUpdate {
            by_wenlan: false,
            from_library: false,
            record: Some(AutoChange {
                said_yes: true,
                ..ai_change(plan, plan.proposer.as_deref(), ai_memories(plan))
            }),
            undo: None,
            undo_kept: BTreeSet::new(),
        })
}

/// Whether the change the plan `card` made has its own Undo.
pub(super) fn has_undo(setup: &Setup, card: &str) -> Result<bool> {
    let _lock = setup.lock_quick()?;
    Ok(setup.load_if_present()?.is_some_and(|manifest| {
        manifest.auto_changes.iter().any(|change| {
            change.state == AutoState::Applied
                && matches!(&change.target, AutoTarget::AiRules { card: of, .. } if of == card)
        })
    }))
}

fn auto_line_of(text: String) -> AutoLine {
    AutoLine {
        text,
        wenlan_worded: false,
        person_made: false,
        page_id: None,
        line: 0,
        source_text: String::new(),
        rule_id: None,
        memory_ids: Vec::new(),
        session_ids: Vec::new(),
    }
}

impl Setup {
    /// The person turned down a change an AI tool proposed: its text is
    /// remembered, so the same text waits for them next time instead of
    /// going on by itself.
    pub(super) fn remember_declined_ai_plan(&self, plan: &PersonalRulePlan) -> Result<()> {
        let _lock = self.lock()?;
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let known = manifest.auto_undone.clone();
        remember_undone(&mut manifest.auto_undone, ai_memories(plan));
        if manifest.auto_undone != known {
            self.save(&manifest)?;
        }
        Ok(())
    }

    /// Apply the plan an AI tool just proposed (held under `plan.id`) when
    /// nothing in it needs the person (UX-SKILL-36, UX-CHAT-19): Wenlan puts
    /// it on, records it as its own and tells the person after, with Undo.
    /// Otherwise the plan stays as the card it was, and the reason is given.
    /// A key-looking line never gets here: building the plan refuses it.
    pub(crate) fn apply_ai_plan_blocking(
        &self,
        plan: &PersonalRulePlan,
        app: Option<&str>,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<AiPlanOutcome> {
        if !matches!(
            crate::security::bind_scope_from_env(),
            crate::security::BindScope::Unset | crate::security::BindScope::Loopback
        ) {
            return Ok(AiPlanOutcome::Waits(
                "Wenlan listens beyond this computer.".into(),
            ));
        }
        if plan.base_conflict {
            return Ok(AiPlanOutcome::Waits(
                "it would replace newer lines Wenlan has.".into(),
            ));
        }
        if !plan.blocked_tools.is_empty()
            || !plan.also_does.is_empty()
            || !plan.skipped_tools.is_empty()
        {
            return Ok(AiPlanOutcome::Waits(
                "a tool's rule file needs a review first.".into(),
            ));
        }
        if reaches_more_tools(plan) {
            return Ok(AiPlanOutcome::Waits(
                "it would give a rule kept to some AI tools to more of them.".into(),
            ));
        }
        // A few lines taken out go on, told after with their words and Undo.
        // Many, all a rule had, or lines from pages are the person's to allow.
        let taken_out = plan.lines_taken_out();
        let from_pages = if taken_out > 0 {
            let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
            page_lines_taken_out(&manifest, plan)?
        } else {
            0
        };
        if taken_out > TAKE_OUT_UNASKED || from_pages > 0 || keeps_nothing(plan) {
            return Ok(AiPlanOutcome::Waits(match taken_out - from_pages {
                0 if from_pages == 1 => "it would take out a line Wenlan added from a page.".into(),
                0 => format!("it would take out {from_pages} lines Wenlan added from pages."),
                theirs if from_pages == 0 => {
                    format!("it would take out {theirs} of the person's lines.")
                }
                theirs => format!(
                    "it would take out {theirs} of the person's lines and {from_pages} Wenlan \
                     added from pages."
                ),
            }));
        }
        if turns_other_rules(plan) {
            return Ok(AiPlanOutcome::Waits(
                "it may change what other rules apply to.".into(),
            ));
        }
        if let Some(limit) = limit_taken_out(plan) {
            return Ok(AiPlanOutcome::Waits(format!(
                "it takes away a limit, \"{limit}\"."
            )));
        }
        if put_in_lines(plan)
            .iter()
            .any(|line| line.chars().any(hidden))
        {
            return Ok(AiPlanOutcome::Waits("it holds hidden characters.".into()));
        }
        if put_in_lines(plan).len() > MOST_LINES_KEPT {
            return Ok(AiPlanOutcome::Waits(
                "it adds more lines than Wenlan can undo.".into(),
            ));
        }
        let memories = ai_memories(plan);
        let _lock = self.lock_quick()?;
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        if memories
            .iter()
            .any(|memory| manifest.auto_undone.contains(memory))
        {
            // The first memory is the whole text (`ai_memories`).
            return Ok(AiPlanOutcome::Declined {
                same_text: manifest.auto_undone.contains(&memories[0]),
            });
        }
        let mut held = find_plan(self, &plan.id, false)?;
        let record = ai_change(plan, app, memories);
        let id = record.id.clone();
        held.auto = Some(AutoUpdate {
            by_wenlan: true,
            from_library: false,
            record: Some(record),
            undo: None,
            undo_kept: BTreeSet::new(),
        });
        let result = self.commit_rule_plan(&held, generated, Answer::default(), render);
        if matches!(&result, Err(error) if waits_for_review(error)) {
            return Ok(AiPlanOutcome::Waits(
                "a tool's rule file needs a review first.".into(),
            ));
        }
        self.settle_plan(&plan.id, true, result)?;
        let mut tools = Vec::new();
        for tool in plan
            .changes
            .iter()
            .flat_map(|change| &change.affected_tools)
        {
            let name = tool_name(tool);
            if !tools.contains(&name) {
                tools.push(name);
            }
        }
        Ok(AiPlanOutcome::Applied {
            id,
            tools,
            took_out: took_out_lines(plan),
        })
    }

    /// Take back the change a yes in the AI tool's question box made, while
    /// the rules still read as it left them.
    pub(super) fn undo_answered_blocking(
        &self,
        id: &str,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<()> {
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let made = read_version(self, &manifest, id)?;
        ensure!(
            made.summary.answered_via == Some(AnsweredVia::AiTool),
            "Only a change answered in the AI tool is undone from its card."
        );
        let master = materialize_confirmed_tool_overrides(&manifest, &self.home);
        ensure!(
            restore_edits(&manifest, &made)?
                .iter()
                .all(|edit| !edit.remove && layer_text(&master, &edit.layer) == edit.text),
            "These rules changed again after this, so Undo would also lose those changes."
        );
        let previous = manifest
            .personal_rule_history
            .iter()
            .position(|known| known == id)
            .and_then(|at| manifest.personal_rule_history.get(at.checked_sub(1)?))
            .context("There is no earlier version of the rules to put back.")?;
        let version = read_version(self, &manifest, previous)?;
        let edits = restore_edits(&manifest, &version)?;
        let plan = build_plan_with_render(
            self,
            edits,
            None,
            generated,
            None,
            Some(version),
            AlsoQuery { with_also: true },
            render,
        )?;
        self.apply_plan_answered(&plan.id, None, generated, None, Answer::default(), render)?;
        Ok(())
    }

    /// Undo an AI tool's change: put back each layer it rewrote, while that
    /// layer still reads as the change left it. A layer the person or another
    /// change rewrote since is not touched, and then nothing is put back.
    fn undo_ai_rules(
        &self,
        layers: &[rule_auto::AiLayerChange],
        undo: AutoUpdate,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        let id = undo.undo.clone().unwrap_or_default();
        ensure!(
            manifest
                .auto_changes
                .iter()
                .any(|change| change.id == id && change.state != AutoState::Undone),
            "That change was already undone."
        );
        let master = materialize_confirmed_tool_overrides(&manifest, &self.home);
        let mut edits = Vec::new();
        for item in layers {
            let now = layer_text(&master, &item.layer);
            if now == item.after {
                edits.push(PersonalRuleEdit {
                    layer: item.layer.clone(),
                    remove: item.before.is_empty()
                        && matches!(item.layer, PersonalRuleLayer::ReadWhenNeeded { .. }),
                    text: item.before.clone(),
                });
            } else {
                let later_ai = manifest.auto_changes.iter().any(|change| {
                    change.id != id
                        && change.state == AutoState::Applied
                        && manifest
                            .auto_changes
                            .iter()
                            .any(|this| this.id == id && change.at >= this.at)
                        && matches!(&change.target, AutoTarget::AiRules { layers, .. }
                            if layers.iter().any(|l| l.layer == item.layer && l.after == now))
                });
                ensure!(
                    now == item.before,
                    "These rules changed again after this, so Undo would also lose those \
                     changes.{} They can change them back by hand on the Rules page, or put \
                     back an earlier version with `wenlan rules history restore <version>`.",
                    if later_ai {
                        " A later change from an AI tool is still on: undo that one first."
                    } else {
                        ""
                    }
                );
            }
        }
        if edits.is_empty() {
            // Every layer is back as it was: nothing to write, and the change
            // must still not come back.
            return self.record_auto(undo);
        }
        let prepared = self.prepare_plan(
            &manifest,
            PlanEdits {
                edits: &edits,
                pages: None,
                restore: None,
                skip_also: false,
                by_wenlan: false,
            },
            generated,
            None,
            render,
        )?;
        let plan = remember_plan(self, prepared, edits, None, None, true)?;
        let mut held = find_plan(self, &plan.id, false)?;
        held.auto = Some(undo);
        let answer = Answer {
            with_also: true,
            via: None,
        };
        let result = self.commit_rule_plan(&held, generated, answer, render);
        self.settle_plan(&plan.id, false, result)?;
        Ok(())
    }
}

fn page_rule_of(line: &AutoLine) -> PageRule {
    PageRule {
        text: line.text.clone(),
        source_text: if line.source_text.is_empty() {
            line.text.clone()
        } else {
            line.source_text.clone()
        },
        location: wenlan_types::personal_rules::PageRuleLocation {
            page_id: line.page_id.clone(),
            line: line.line.max(1),
        },
        rule_id: line.rule_id.clone().unwrap_or_default(),
        author: None,
        proposer: None,
        person_made: line.person_made,
        source_page_id: String::new(),
        source_quote: String::new(),
    }
}

fn kind_of(change: &AutoChange) -> AppliedChangeKind {
    if matches!(change.target, AutoTarget::AiRules { .. }) {
        return AppliedChangeKind::Changed;
    }
    match change.op {
        AutoOp::Add => AppliedChangeKind::Added,
        AutoOp::Remove => AppliedChangeKind::TakenOut,
    }
}

pub(super) fn from_of(change: &AutoChange) -> AppliedChangeFrom {
    match (change.caller, &change.target) {
        (AutoCaller::WeeklyRetro, AutoTarget::ReadWhenNeeded { .. }) => {
            AppliedChangeFrom::WeeklyLessons
        }
        (AutoCaller::WeeklyRetro, _) => AppliedChangeFrom::WeeklyPreferences,
        _ => AppliedChangeFrom::Pages,
    }
}

fn line_of(change: &AutoChange) -> AppliedChangeLine {
    AppliedChangeLine {
        id: change.id.clone(),
        kind: kind_of(change),
        by: match &change.target {
            AutoTarget::AiRules { app, .. } if !app.is_empty() => Some(app.clone()),
            _ => None,
        },
        from: from_of(change),
        count: change.lines.len(),
        at: change.at.max(0) as u64,
        waiting: change.state == AutoState::Waiting,
        texts: told_texts(change),
    }
}

/// The result lines still shown: applied within the last 7 days and not
/// undone, newest first. Not rows, and not counted with what needs the person.
pub(in crate::rulesync_routes) fn result_lines(manifest: &Manifest) -> Vec<AppliedChangeLine> {
    let at = now();
    let mut lines: Vec<_> = manifest
        .auto_changes
        .iter()
        // Kept oldest first: two in one second still list the later one first.
        .rev()
        .filter(|change| change.shown(at) && !change.lines.is_empty())
        .map(line_of)
        .collect();
    lines.sort_by_key(|line| std::cmp::Reverse(line.at));
    lines
}

/// Changes that took rules out, no longer shown as a result line, with the
/// rules nobody put back: they stay out of the tools until Undo, however old.
pub(in crate::rulesync_routes) fn held_back_changes(manifest: &Manifest) -> Vec<AppliedChangeLine> {
    let at = now();
    let shared: BTreeSet<String> = manifest
        .master
        .shared
        .lines()
        .map(rule_auto::text_of)
        .collect();
    manifest
        .auto_changes
        .iter()
        .rev()
        .filter(|change| {
            change.state == AutoState::Applied
                && !change.shown(at)
                && kind_of(change) == AppliedChangeKind::TakenOut
        })
        .filter_map(|change| {
            let mut change = change.clone();
            change
                .lines
                .retain(|line| !shared.contains(&wenlan_core::skill_grow::normalized(&line.text)));
            (!change.lines.is_empty()).then(|| line_of(&change))
        })
        .collect()
}

/// What `GET /api/rules/personal/applied` answers.
pub(in crate::rulesync_routes) fn changes_of(manifest: &Manifest) -> AppliedChanges {
    let mut changes = result_lines(manifest);
    changes.extend(
        manifest
            .auto_changes
            .iter()
            .filter(|change| change.state == AutoState::Waiting)
            .map(line_of),
    );
    let (memories, texts): (Vec<_>, Vec<_>) = manifest
        .auto_undone
        .iter()
        .cloned()
        .partition(|entry| entry.starts_with("preference:") || entry.starts_with("lesson:"));
    AppliedChanges {
        changes,
        undone: texts,
        undone_memories: memories,
    }
}

pub(in crate::rulesync_routes) async fn list(
    headers: HeaderMap,
) -> Result<Json<AppliedChanges>, ServerError> {
    require_local_reader(&headers)?;
    tokio::task::spawn_blocking(|| {
        let manifest = data_only_setup().load_if_present()?;
        Ok::<_, anyhow::Error>(
            manifest
                .map(|manifest| changes_of(&manifest))
                .unwrap_or_default(),
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

/// Undo is the person's alone: an AI tool cannot take back what Wenlan did
/// for the person, nor put it back. Their press on the card in a chat comes
/// through `ai_tool::undo`.
pub(in crate::rulesync_routes) async fn undo(
    State(state): State<SharedState>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<AppliedChangeUndone>, ServerError> {
    require_local_person(&headers)?;
    let _serial = crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await;
    let generated = tool_lines_within(&state, LIBRARY_WAIT).await?;
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let session = RenderSession::new(&setup.binary);
        setup.undo_applied_blocking(&id, &generated, &|tool, text| {
            setup.render_member_rule(&session, tool, text)
        })
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

/// Whether any of `ids` stands in the shared rules. A change that still waits
/// wrote nothing yet, so its undo touches no tool's file.
pub(crate) async fn any_applied(ids: Vec<String>) -> Result<bool, ServerError> {
    tokio::task::spawn_blocking(move || {
        let setup = data_only_setup();
        let manifest = {
            let _lock = setup.lock()?;
            setup.load_if_present()?.unwrap_or_else(empty_manifest)
        };
        anyhow::Ok(
            manifest
                .auto_changes
                .iter()
                .any(|change| change.state == AutoState::Applied && ids.contains(&change.id)),
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)
}

/// Undo each of `ids` that is not undone yet. The caller holds
/// [`crate::skill_grow::SKILLS_MUTATION_LOCK`] and checked that the person
/// asked.
pub(crate) async fn undo_all(
    ids: Vec<String>,
    generated: crate::skill_grow::ToolFileLines,
) -> Result<(), ServerError> {
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let session = RenderSession::new(&setup.binary);
        for id in ids {
            let stands = {
                let _lock = setup.lock()?;
                let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
                let mut changes = manifest.auto_changes.iter();
                changes.any(|change| change.id == id && change.state != AutoState::Undone)
            };
            if stands {
                setup.undo_applied_blocking(&id, &generated, &|tool, text| {
                    setup.render_member_rule(&session, tool, text)
                })?;
            }
        }
        anyhow::Ok(())
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)
}

/// Apply `request` by Wenlan once the library is read. The caller holds
/// [`crate::skill_grow::SKILLS_MUTATION_LOCK`].
pub(crate) async fn apply_by_wenlan_with(
    generated: crate::skill_grow::ToolFileLines,
    request: AutoRequest,
) -> Result<AutoOutcome, ServerError> {
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let session = RenderSession::new(&setup.binary);
        setup.apply_by_wenlan_blocking(&generated, request, &|tool, text| {
            setup.render_member_rule(&session, tool, text)
        })
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)
}

/// [`apply_by_wenlan_with`], reading the library first.
pub(crate) async fn apply_by_wenlan(
    state: &SharedState,
    request: AutoRequest,
) -> Result<AutoOutcome, ServerError> {
    let generated = tool_lines_within(state, LIBRARY_WAIT).await?;
    apply_by_wenlan_with(generated, request).await
}

/// Keep these Space lines off the tools (see [`Setup::hold_back_blocking`]).
pub(crate) async fn hold_back(lines: Vec<AutoLine>) -> Result<bool, ServerError> {
    tokio::task::spawn_blocking(move || rendering_setup()?.hold_back_blocking(lines))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(server_error)
}

/// The Space lines kept off the tools (see [`Setup::held_back_lines`]).
pub(crate) async fn held_back_lines() -> Result<BTreeSet<(String, String)>, ServerError> {
    tokio::task::spawn_blocking(|| data_only_setup().held_back_lines())
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(server_error)
}

/// The entries the person undid (texts, `preference:<id>`, `lesson:<id>`).
pub(crate) async fn undone_entries() -> Result<BTreeSet<String>, ServerError> {
    tokio::task::spawn_blocking(|| {
        Ok::<_, anyhow::Error>(
            data_only_setup()
                .load_if_present()?
                .map(|manifest| manifest.auto_undone)
                .unwrap_or_default(),
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)
}

/// One line of a page, with what it rests on, as a change records it.
pub(crate) fn auto_line(rule: &PageRule, evidence: &Evidence) -> AutoLine {
    AutoLine {
        text: rule.text.clone(),
        wenlan_worded: false,
        person_made: rule.person_made,
        page_id: rule.location.page_id.clone(),
        line: rule.location.line,
        source_text: rule.source_text.clone(),
        rule_id: Some(rule.rule_id.clone()),
        memory_ids: if rule.is_preference() {
            vec![rule.rule_id.clone()]
        } else {
            Vec::new()
        },
        session_ids: evidence.sessions.iter().cloned().collect(),
    }
}

/// A line with no source page recorded cannot be judged: it stays where it
/// is, never taken out and never moved by the cleanup.
pub(crate) fn not_judged(rule: &PageRule) -> bool {
    !rule.person_made && rule.location.page_id.is_some() && rule.source_page_id.is_empty()
}

/// The evidence behind each rule of `snapshot`, in order. A line the person
/// made, and a confirmed preference, passes without a lookup.
pub(crate) async fn rule_evidence(
    db: &wenlan_core::db::MemoryDB,
    snapshot: &PageRuleSnapshot,
) -> Result<Vec<Evidence>, ServerError> {
    let mut reads = SentenceReads::default();
    let mut out = Vec::with_capacity(snapshot.rules.len());
    for rule in &snapshot.rules {
        let evidence = match (&rule.location.page_id, rule.person_made) {
            (_, true) | (None, _) => Evidence::the_persons_own(),
            (Some(_), false) if not_judged(rule) => Evidence::default(),
            (Some(_), false) => {
                // The same judgment as the nightly pass: on the page the
                // line was taken from and what it quotes there, not on the
                // rules page it now sits on.
                wenlan_core::rule_evidence::line_evidence_with(
                    db,
                    &mut reads,
                    &rule.source_page_id,
                    &rule.source_quote,
                )
                .await?
            }
        };
        out.push(evidence);
    }
    Ok(out)
}

/// The result of the one-time cleanup, for a caller that wants to say it.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct CleanupOutcome {
    pub moved: usize,
    pub taken_out: usize,
}

impl Setup {
    /// The one-time cleanup (UX-SKILL-52), once the evidence is known: lines
    /// that pass go into shared rules quietly; lines that fail stay out of
    /// shared, so they stop reaching tools, as one change with one Undo.
    /// `evidence` lines up with `snapshot.rules`.
    pub(crate) fn cleanup_blocking(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        snapshot: PageRuleSnapshot,
        evidence: &[Evidence],
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<CleanupOutcome> {
        ensure!(
            snapshot.rules.len() == evidence.len(),
            "The evidence does not match the rules."
        );
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        if !manifest.adopted
            || manifest.settings_only
            || !pages::merge_offered(&manifest)
            || !snapshot.has_candidates()
        {
            return Ok(CleanupOutcome::default());
        }
        // One line stays once: a second page with the same sentence adds its
        // provenance to the first, so it passes when either does.
        let mut passing = PageRuleSnapshot {
            excluded: snapshot.excluded.clone(),
            revisions: snapshot.revisions.clone(),
            ..Default::default()
        };
        let mut failing = Vec::new();
        for (rule, evidence) in snapshot.rules.iter().zip(evidence) {
            if not_judged(rule) {
                continue;
            }
            if evidence.passes() || rule.person_made {
                passing.rules.push(rule.clone());
            } else {
                failing.push(auto_line(rule, evidence));
            }
        }
        // A failing line another page lets through is not taken out.
        let passing_texts: BTreeSet<String> = passing
            .rules
            .iter()
            .map(|rule| wenlan_core::skill_grow::normalized(&rule.text))
            .collect();
        failing.retain(|line| {
            !passing_texts.contains(&wenlan_core::skill_grow::normalized(&line.text))
        });
        // The person's own shared lines are never taken out, and a
        // failing line a shared line of the person's already says changes
        // nothing.
        let decisions = rule_auto::decide(
            &failing,
            &shared_lines(&manifest)?,
            &manifest.auto_undone,
            AutoOp::Remove,
        );
        // One line is taken out once per distinct text: a sentence several
        // pages repeat is one line.
        let failing: Vec<AutoLine> = rule_auto::going(&decisions);
        let taken_out = failing.len();
        let record = (!failing.is_empty()).then(|| AutoChange {
            id: Uuid::new_v4().simple().to_string(),
            at: now(),
            caller: AutoCaller::Cleanup,
            op: AutoOp::Remove,
            target: AutoTarget::Shared,
            lines: failing,
            state: AutoState::Applied,
            said_yes: false,
            skipped_tools: Vec::new(),
        });
        let moved = passing.rules.len();
        if passing.rules.is_empty() {
            self.mark_merged_by_wenlan(record)?;
            return Ok(CleanupOutcome { moved, taken_out });
        }
        self.change_page_rules_as(
            generated,
            PageChange {
                snapshot: passing,
                remove: BTreeSet::new(),
                confirmed: true,
                proposer: Some(PAGES_PROPOSER.into()),
            },
            Extras {
                merge: true,
                auto: Some(AutoUpdate {
                    by_wenlan: true,
                    from_library: false,
                    record,
                    undo: None,
                    undo_kept: BTreeSet::new(),
                }),
                ..Default::default()
            },
            render,
        )?;
        Ok(CleanupOutcome { moved, taken_out })
    }
}

/// The daemon's rules tick: retry a change that waited, and run the
/// one-time cleanup while the page rules were never answered. Quiet: nothing
/// here asks the person, and a failure only means it tries again next tick.
pub(crate) async fn rules_tick(state: &SharedState) {
    // A pass over the library never blocks the tick behind another one.
    let Ok(_serial) = crate::skill_grow::SKILLS_MUTATION_LOCK.try_lock() else {
        return;
    };
    if let Err(error) = retry_waiting(state).await {
        tracing::debug!(%error, "[rules] a waiting change stays waiting");
    }
    if let Err(error) = cleanup(state).await {
        tracing::debug!(%error, "[rules] the one-time cleanup waits for the next tick");
    }
    if let Err(error) = recheck(state).await {
        tracing::debug!(%error, "[rules] lines from pages are judged at a later tick");
    }
}

async fn retry_waiting(state: &SharedState) -> Result<(), ServerError> {
    let waiting: Vec<AutoChange> = tokio::task::spawn_blocking(|| {
        Ok::<_, anyhow::Error>(
            data_only_setup()
                .load_if_present()?
                .map(|manifest| {
                    manifest
                        .auto_changes
                        .into_iter()
                        .filter(|change| change.state == AutoState::Waiting)
                        .collect()
                })
                .unwrap_or_default(),
        )
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)?;
    for change in waiting {
        let snapshot = PageRuleSnapshot {
            rules: change.lines.iter().map(page_rule_of).collect(),
            ..Default::default()
        };
        let generated = tool_lines_within(state, LIBRARY_WAIT).await?;
        let request = AutoRequest {
            caller: change.caller,
            target: change.target,
            op: change.op,
            lines: change.lines,
            waiting_id: Some(change.id),
            snapshot,
        };
        tokio::task::spawn_blocking(move || {
            let setup = rendering_setup()?;
            if !wenlan_core::rulesync_personal::enabled() {
                return Ok(AutoOutcome::Nothing);
            }
            let session = RenderSession::new(&setup.binary);
            setup.apply_by_wenlan_blocking(&generated, request, &|tool, text| {
                setup.render_member_rule(&session, tool, text)
            })
        })
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(server_error)?;
    }
    Ok(())
}

/// When the one-time cleanup last had to wait. While something waits, the
/// evidence is not read again for an hour: reading it costs the library.
static CLEANUP_WAITED: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
const CLEANUP_BACKOFF: std::time::Duration = std::time::Duration::from_secs(60 * 60);

fn cleanup_backing_off() -> bool {
    CLEANUP_WAITED
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .is_some_and(|at| at.elapsed() < CLEANUP_BACKOFF)
}

fn cleanup_waited(waited: bool) {
    *CLEANUP_WAITED
        .lock()
        .unwrap_or_else(|error| error.into_inner()) = waited.then(std::time::Instant::now);
}

/// Count only generated page rules that reached a tool file.
pub(super) fn cleanup_delivered(setup: &Setup) -> Result<Option<BTreeSet<String>>> {
    use wenlan_core::skill_grow::{HOW_I_WORK_HEADING, TOOL_RULES_HEADING};

    let Some(manifest) = setup.load_if_present()?.filter(|manifest| {
        manifest.adopted
            && !manifest.settings_only
            && pages::merge_offered(manifest)
            && !must_wait(manifest, false)
    }) else {
        return Ok(None);
    };
    let mut delivered = BTreeSet::new();
    for (_, receipt) in manifest.active_deliveries() {
        let Kind::Rule {
            target,
            base,
            authored_ends,
            ..
        } = &receipt.kind
        else {
            continue;
        };
        let generated = match authored_ends {
            Some([_, end]) => base.get(*end..),
            None => {
                let authored = manifest.master.authored_rule_text(target);
                if !legacy_delivery_matches(base, &authored, target) {
                    continue;
                }
                base.rfind("## How I work\n")
                    .filter(|at| *at >= authored.trim_end().len())
                    .map(|at| &base[at..])
            }
        };
        let (Some(generated), Ok(file)) = (generated, text(&receipt.delivered)) else {
            continue;
        };
        let sent: BTreeSet<_> = file.lines().collect();
        let mut in_rules = false;
        for line in generated.lines() {
            if line.starts_with('#') {
                in_rules = matches!(
                    line.strip_prefix("## "),
                    Some(TOOL_RULES_HEADING | HOW_I_WORK_HEADING)
                );
            } else if in_rules && sent.contains(line) {
                if let Some(rule) = line.strip_prefix("- ") {
                    delivered.insert(rule.to_owned());
                }
            }
        }
    }
    Ok(Some(delivered))
}

/// A slow library read in the cleanup backs it off, like a slow write does.
async fn cleanup_read<T>(
    read: impl std::future::Future<Output = Result<T, ServerError>>,
) -> Result<T, ServerError> {
    let result = library_within(LIBRARY_WAIT, read).await;
    if matches!(&result, Err(ServerError::Conflict(reason)) if reason == refusal::RULES_BUSY) {
        cleanup_waited(true);
    }
    result
}

async fn cleanup(state: &SharedState) -> Result<(), ServerError> {
    if cleanup_backing_off() || !page_rules_unanswered()? {
        return Ok(());
    }
    let Some(delivered) = tokio::task::spawn_blocking(|| cleanup_delivered(&data_only_setup()))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map_err(server_error)?
    else {
        return Ok(());
    };
    let (db, root) = {
        let state = state.read().await;
        (
            state.db.clone().ok_or(ServerError::DbNotInitialized)?,
            state.lint_config.page_root().map(Path::to_path_buf),
        )
    };
    let snapshot = cleanup_read(crate::skill_grow::page_rules::all_with_delivered(
        &db,
        root.as_deref(),
        &delivered,
    ))
    .await?;
    if !snapshot.has_candidates() {
        return Ok(());
    }
    let evidence = cleanup_read(rule_evidence(&db, &snapshot)).await?;
    let generated = cleanup_read(tool_lines_within(state, LIBRARY_WAIT)).await?;
    let outcome = tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        if !wenlan_core::rulesync_personal::enabled() {
            return Ok(None);
        }
        let session = RenderSession::new(&setup.binary);
        setup
            .cleanup_blocking(&generated, snapshot, &evidence, &|tool, text| {
                setup.render_member_rule(&session, tool, text)
            })
            .map(Some)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?;
    cleanup_waited(outcome.is_err());
    if outcome.map_err(server_error)?.is_none() {
        return Ok(());
    }
    record_the_library_yes_after_cleanup(super::pages::page_rules_state()?)
}

impl Setup {
    /// The shared lines Wenlan took from one page or preference by itself,
    /// for [`recheck`]. `None` when they were judged already, or there is no
    /// setup they could be in yet.
    pub(crate) fn lines_to_recheck(&self) -> Result<Option<Vec<AutoLine>>> {
        let Some(manifest) = self.load_if_present()?.filter(|manifest| {
            manifest.adopted
                && !manifest.settings_only
                && manifest.page_rules == PageRulesState::Merged
                && !manifest.page_rules_rechecked
        }) else {
            return Ok(None);
        };
        let lines = shared_lines(&manifest)?
            .into_iter()
            .filter_map(|(text, origin)| {
                let origin = origin.filter(|origin| !origin.kept_shared)?;
                let [page] = origin.pages.as_slice() else {
                    return None;
                };
                (page.proposer == PAGES_PROPOSER && page.confirmer == rule_auto::WENLAN).then(
                    || {
                        let text = text.trim();
                        let text = text.strip_prefix("- ").unwrap_or(text).to_owned();
                        let preference = page.rule_id.starts_with("preference:");
                        AutoLine {
                            source_text: text.clone(),
                            text,
                            wenlan_worded: false,
                            person_made: false,
                            page_id: page.location.page_id.clone(),
                            line: page.location.line,
                            memory_ids: preference
                                .then(|| page.rule_id.clone())
                                .into_iter()
                                .collect(),
                            rule_id: Some(page.rule_id.clone()),
                            session_ids: Vec::new(),
                        }
                    },
                )
            });
        Ok(Some(lines.collect()))
    }

    pub(crate) fn mark_rechecked(&self) -> Result<()> {
        let _lock = self.lock()?;
        if let Some(mut manifest) = self.load_if_present()? {
            manifest.page_rules_rechecked = true;
            self.save(&manifest)?;
        }
        Ok(())
    }
}

/// Lines Wenlan put into shared rules from pages before a rule had to be the
/// person's own words are judged once by today's bar (UX-SKILL-51): one that
/// fails is taken out, told once, with Undo.
async fn recheck(state: &SharedState) -> Result<(), ServerError> {
    if cleanup_backing_off() {
        return Ok(());
    }
    let Some(lines) = data_only_setup().lines_to_recheck().map_err(server_error)? else {
        return Ok(());
    };
    let failing = if lines.is_empty() {
        lines
    } else {
        let db = state.read().await.db.clone();
        let db = db.ok_or(ServerError::DbNotInitialized)?;
        cleanup_read(not_their_words(&db, lines)).await?
    };
    if !failing.is_empty() {
        let request = AutoRequest {
            caller: AutoCaller::Cleanup,
            target: AutoTarget::Shared,
            op: AutoOp::Remove,
            lines: failing,
            waiting_id: None,
            snapshot: PageRuleSnapshot::default(),
        };
        let applied = apply_by_wenlan(state, request).await;
        cleanup_waited(applied.is_err());
        applied?;
    }
    data_only_setup().mark_rechecked().map_err(server_error)
}

/// The ones of `lines` that were read where they came from, a page or a
/// preference, and are not the person's own words there. One whose origin is
/// not on record any more, or whose page was reworded since, is left alone.
pub(crate) async fn not_their_words(
    db: &wenlan_core::db::MemoryDB,
    lines: Vec<AutoLine>,
) -> Result<Vec<AutoLine>, ServerError> {
    let states = db.space_rules_states().await?;
    let mut reads = SentenceReads::default();
    let mut failing = Vec::new();
    for line in lines {
        let id = line.rule_id.as_deref().unwrap_or_default();
        let theirs = if let Some(memory) = id.strip_prefix("preference:") {
            // Its own words, not the line: that is written for a tool's file.
            match db.get_memory_detail(memory).await? {
                Some(saved) => db.memory_in_own_words(memory, &saved.content).await?,
                None => true,
            }
        } else {
            match states.iter().flat_map(|s| &s.lines).find(|l| l.id == id) {
                Some(rule) if db.get_page(&rule.source_page_id).await?.is_some() => {
                    let ais = wenlan_core::rule_evidence::quotes_an_ai_sentence;
                    !ais(db, &mut reads, rule).await?
                }
                _ => true,
            }
        };
        if !theirs {
            failing.push(line);
        }
    }
    Ok(failing)
}

/// Once the page rules are no longer unanswered, the library's one yes was
/// never asked for: Spaces the person accepted one at a time share it now
/// (UX-SKILL-1). Only while the feature is on.
pub(crate) fn record_the_library_yes_after_cleanup(
    page_rules: PageRulesState,
) -> Result<(), ServerError> {
    if !page_rules.is_unanswered() && wenlan_core::config::load_config().skills_from_library {
        crate::skill_grow::record_library_answer(true)?;
    }
    Ok(())
}

/// A setup that is adopted and holds nothing, for a test of what is recorded.
#[cfg(test)]
pub(crate) fn adopt_for_test() {
    let setup = Setup::system().unwrap();
    std::fs::create_dir_all(&setup.data).unwrap();
    std::fs::create_dir_all(&setup.home).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&setup.data, std::fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut manifest = empty_manifest();
    manifest.adopted = true;
    setup.save(&manifest).unwrap();
}
