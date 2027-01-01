// SPDX-License-Identifier: Apache-2.0
//! Preview and commit personal shared and per-tool rule changes.

pub(crate) mod ai_tool;
pub(crate) mod applied;
mod carry;
pub(crate) mod library;
mod pages;
#[cfg(test)]
pub(super) mod tests;
pub(crate) mod untold;
#[cfg(test)]
pub(crate) use pages::removed_tool_file_for_test;
pub(crate) use pages::{
    merged_page_rules, page_change_ready, page_rules_merged, page_rules_unanswered, PageRule,
    PageRuleSnapshot, PageRulesState,
};
use pages::{PagePlan, MERGE_CAUSE, PAGES_PROPOSER, PAGE_CHANGE_CAUSE};

use std::sync::Mutex;
use std::time::Duration;

use axum::extract::Path as RoutePath;
use axum::extract::Query;
use serde::Serialize;
use uuid::Uuid;
use wenlan_core::rulesync_rule_plan::{
    confirmed_personal_rule_origins, personal_rule_content_digest, personal_rule_edit_diffs,
    preview_personal_rule_edits,
};
use wenlan_types::personal_rules::{
    newest_origin, refusal, HAND_EDIT_SUFFIX, RULES_FILE_SEPARATOR, RULES_FILE_SUFFIX,
};
use wenlan_types::personal_rules::{
    AiToolAnswerRequest, AiToolPlanKind, AiToolWaitingPlan, AlsoStep, AlsoStepKind, AnsweredVia,
};
use wenlan_types::personal_rules::{
    PersonalRuleApplyRequest, PersonalRuleEdit, PersonalRuleLayer, PersonalRuleLayerOrigins,
    PersonalRuleOrigin, PersonalRulePlan, PersonalRuleProposeRequest, PersonalRuleReadWhenNeeded,
    PersonalRuleShow, PersonalRuleShowRequest, PersonalRuleToolText, PersonalRuleVersion,
    PersonalRuleVersionSummary, PersonalRulesOverview, SkippedTool, WebSuggestionStatus,
};
use wenlan_types::rulesync::RulesSetupCode;

use super::*;

const PLAN_LIFETIME: Duration = Duration::from_secs(24 * 60 * 60);
/// A web app's suggestion waits for the person however long it takes.
pub(super) const NEVER_EXPIRES: i64 = wenlan_types::personal_rules::PLAN_NEVER_EXPIRES;
const MAX_PLANS: usize = 32;
const HISTORY_DIRECTORY: &str = "rule-history";
const TEAM_RULES_MOVED_CAUSE: &str = "team-rules-moved";
const TEAM_RULES_MOVED_SUMMARY: &str = "Team rules moved out of your global tool files. They now appear only in your team's repositories.";

static PLANS_LOCK: Mutex<()> = Mutex::new(());
const PLANS_FILE: &str = "personal-plans.json";
/// What starts the signature of a plan made by this version of Wenlan.
const SIGNED_BY: &str = concat!(env!("CARGO_PKG_VERSION"), ":");

/// Whether two plans were made from the same rules, whichever versions of
/// Wenlan signed them (one from before 0.25 names none).
fn same_signature(one: &str, other: &str) -> bool {
    let bare = |signature: &str| signature.rsplit(':').next().map(str::to_owned);
    bare(one) == bare(other)
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HeldPlan {
    home: PathBuf,
    data: PathBuf,
    response: PersonalRulePlan,
    edits: Vec<PersonalRuleEdit>,
    signature: String,
    restore: Option<PersonalRuleVersion>,
    pages: Option<PagePlan>,
    /// Set when Wenlan applies the change by itself (UX-SKILL-51), or undoes
    /// one: what to record with it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auto: Option<applied::AutoUpdate>,
}

struct Prepared {
    plan: PersonalRulePlan,
    operations: Vec<Pending>,
    next_master: PersonalMaster,
    next_authored: BTreeMap<PathBuf, restore_rules::AuthoredRules>,
    signature: String,
    page_origins: Option<Vec<Option<PersonalRuleOrigin>>>,
}

struct PlanEdits<'a> {
    edits: &'a [PersonalRuleEdit],
    pages: Option<&'a PagePlan>,
    restore: Option<&'a PersonalRuleVersion>,
    /// "Apply without these": a tool an "Also does" step would reach is
    /// skipped instead, as before the step existed.
    skip_also: bool,
    /// Wenlan applies the page lines itself: their records say `wenlan`
    /// confirmed them, never the person.
    by_wenlan: bool,
}

/// `?with_also=true` is sent by a client that shows a plan's "Also does"
/// steps. Any other client gets the plan without them, as it was before the
/// steps existed, and applies it that way (UX-SKILL-40).
#[derive(Debug, Default, Clone, Copy, serde::Deserialize)]
pub(super) struct AlsoQuery {
    #[serde(default)]
    pub(super) with_also: bool,
}

impl AlsoQuery {
    /// The plan as this client shows it.
    pub(super) fn shown(self, plan: PersonalRulePlan) -> PersonalRulePlan {
        if self.with_also {
            plan
        } else {
            plan.without_steps()
        }
    }
}

/// How the person answered a waiting plan.
#[derive(Clone, Copy, Default)]
struct Answer {
    /// The person saw the plan's "Also does" steps and said yes to them.
    /// Without it the steps are left out ("Apply without these").
    with_also: bool,
    /// Where the person answered, when not in Wenlan itself.
    via: Option<AnsweredVia>,
}

impl Answer {
    /// Only the person's yes in Wenlan itself (the CLI at a terminal or the
    /// web app) changes the team's copies of their shared rules. A yes
    /// relayed by an AI tool never does (UX-RULE-SHARE-1): the question it
    /// answered named only the person's own rules.
    fn changes_team(&self) -> bool {
        self.via.is_none()
    }
}

/// The data-root files are private, and AI callers may only read or propose
/// through a local daemon. A hosted team caller never sees personal rules.
pub(super) fn require_local_reader(headers: &HeaderMap) -> Result<(), ServerError> {
    if !matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    ) || !crate::team_actor::can_read_private_memories(headers)
    {
        return Err(ServerError::ValidationError(
            "Personal rules are available only to this computer's person and AI tools.".into(),
        ));
    }
    Ok(())
}

fn proposer(headers: &HeaderMap) -> Result<Option<String>, ServerError> {
    if !ai_caller(headers) {
        return Ok(None);
    }
    let name = crate::agent_presence::agent_name_header(headers)
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            crate::session_routes::extract_session_ref(headers).map(|session| session.tool)
        });
    let Some(name) = name else {
        // A session without a tool name is still an AI caller. Do not invent
        // the tool's identity in history.
        return Ok(None);
    };
    if name
        .chars()
        .any(|ch| ch.is_control() || wenlan_core::skill_registry::is_invisible(ch))
        || !credential_line_numbers(&name).is_empty()
    {
        return Err(ServerError::ValidationError("Invalid AI tool name.".into()));
    }
    Ok(Some(name))
}

fn empty_master() -> PersonalMaster {
    PersonalMaster {
        read_when_needed: Default::default(),
        shared: String::new(),
        overlays: BTreeMap::new(),
        unenrolled_overlays: BTreeSet::new(),
        kept_own_rule_files: BTreeSet::new(),
        claude_imported_rules: None,
        codex_sync_replaced: false,
        skills: Vec::new(),
        overrides: BTreeMap::new(),
    }
}

fn empty_manifest() -> Manifest {
    Manifest::new(empty_master(), BTreeMap::new())
}

fn canonical_layer(layer: PersonalRuleLayer) -> Result<PersonalRuleLayer> {
    let tool = match layer {
        PersonalRuleLayer::Shared => return Ok(PersonalRuleLayer::Shared),
        PersonalRuleLayer::ReadWhenNeeded { name } => {
            check_read_when_needed_name(&name)?;
            return Ok(PersonalRuleLayer::ReadWhenNeeded { name });
        }
        PersonalRuleLayer::Tool { tool } => tool,
    };
    let key = wenlan_types::personal_rules::rule_tool_key(&tool);
    let target = PERSONAL_TARGETS
        .iter()
        .find(|target| wenlan_types::personal_rules::tool_name_key(target.id) == key)
        .context(refusal::UNKNOWN_TOOL)?;
    Ok(PersonalRuleLayer::Tool {
        tool: target.id.to_owned(),
    })
}

fn canonical_edits(edits: Vec<PersonalRuleEdit>) -> Result<Vec<PersonalRuleEdit>> {
    edits
        .into_iter()
        .map(|edit| {
            Ok(PersonalRuleEdit {
                layer: canonical_layer(edit.layer)?,
                text: edit.text,
                remove: edit.remove,
            })
        })
        .collect()
}

/// An AI tool often sends the whole text without its last line break. That is
/// no change to a rule, and counted as one it reads as the last rule being
/// replaced by itself and keeps the question box from showing the change, so
/// the text ends the way the rules it replaces do.
fn keep_last_line_break(
    setup: &Setup,
    mut edits: Vec<PersonalRuleEdit>,
) -> Result<Vec<PersonalRuleEdit>> {
    let Some(manifest) = setup.load_if_present()? else {
        return Ok(edits);
    };
    // Edits that cannot be previewed are refused where the plan is made.
    let Ok(changes) = preview_personal_rule_edits(&manifest.master, &edits) else {
        return Ok(edits);
    };
    for edit in edits.iter_mut().filter(|edit| !edit.text.is_empty()) {
        let Some(change) = changes.iter().find(|change| change.layer == edit.layer) else {
            continue;
        };
        let ends = change.before.is_empty() || change.before.ends_with('\n');
        if ends && !edit.text.ends_with('\n') {
            edit.text.push_str(if change.before.contains("\r\n") {
                "\r\n"
            } else {
                "\n"
            });
        } else if !ends && edit.text.ends_with('\n') {
            edit.text
                .truncate(edit.text.trim_end_matches(['\r', '\n']).len());
        }
    }
    Ok(edits)
}

fn origin_lines(
    manifest: &Manifest,
    layer: &PersonalRuleLayer,
    text: &str,
) -> Result<Vec<Option<PersonalRuleOrigin>>> {
    let digest = personal_rule_content_digest(layer, text)?;
    let count = text.split_inclusive('\n').count();
    Ok(manifest
        .personal_rule_origins
        .iter()
        .find(|record| {
            record.layer == *layer
                && record.content_digest == digest
                && record.lines.len() == count
                && record
                    .lines
                    .iter()
                    .flatten()
                    .all(|origin| origin.layer == *layer)
        })
        .map_or_else(|| vec![None; count], |record| record.lines.clone()))
}

fn show_layer(
    manifest: &Manifest,
    home: &Path,
    layer: &PersonalRuleLayer,
) -> Result<PersonalRuleShow> {
    show_layer_text(manifest, home, layer, false)
}

/// `for_history` records a tool's own layer even while that tool keeps its
/// own version of a shared line; that version stays in Wenlan beside it.
fn show_layer_text(
    manifest: &Manifest,
    home: &Path,
    layer: &PersonalRuleLayer,
    for_history: bool,
) -> Result<PersonalRuleShow> {
    let master = materialize_confirmed_tool_overrides(manifest, home);
    let text = match layer {
        PersonalRuleLayer::Shared => master.shared.clone(),
        PersonalRuleLayer::Tool { tool } => {
            ensure!(personal_target(tool).is_some(), refusal::UNKNOWN_TOOL);
            if !for_history && master.kept_own_rule_files.contains(tool) {
                let name =
                    personal_target(tool).map_or(tool.as_str(), |item| item.tool.display_name());
                bail!(refusal::tool_keeps_own_version(
                    name,
                    personal_target(tool).map(|item| item.agent)
                ));
            }
            master.overlays.get(tool).cloned().unwrap_or_default()
        }
        PersonalRuleLayer::ReadWhenNeeded { name } => master
            .read_when_needed
            .get(name)
            .context(refusal::NO_SUCH_RULE)?
            .document(),
    };
    let origins = origin_lines(manifest, layer, &text)?;
    let mut tools = BTreeSet::new();
    for (_, delivery) in manifest.active_deliveries() {
        if let Kind::Rule { target, .. } = &delivery.kind {
            if matches!(layer, PersonalRuleLayer::Shared)
                || matches!(layer, PersonalRuleLayer::Tool { tool } if tool == target)
                || matches!(layer, PersonalRuleLayer::ReadWhenNeeded { name }
                    if master.read_when_needed[name].applies_to(target))
            {
                tools.insert(target.clone());
            }
        }
    }
    Ok(PersonalRuleShow {
        layer: layer.clone(),
        version: sync_version(Sha256::new_with_prefix(text.as_bytes())),
        text,
        origins,
        affected_tools: tools.into_iter().collect(),
        last_suggestion: None,
    })
}

/// The person's rules, or the plan itself, changed after the preview: this
/// plan can never apply as shown.
#[derive(Debug)]
struct PlanOutOfDate(&'static str);

/// The saved item is not what it was made as; it leaves, unlike [`PlanOutOfDate`].
#[derive(Debug)]
struct InvalidPlan;

impl std::fmt::Display for InvalidPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The plan changed after it was shown. Propose the change again.")
    }
}
impl std::error::Error for InvalidPlan {}

/// Waiting changes whose yes was refused as out of date since this started:
/// the same text suggested again is made new and takes their place.
static REFUSED_AS_OUT_OF_DATE: std::sync::Mutex<BTreeSet<String>> =
    std::sync::Mutex::new(BTreeSet::new());

pub(super) fn refused_as_out_of_date(id: &str) -> bool {
    REFUSED_AS_OUT_OF_DATE
        .lock()
        .is_ok_and(|refused| refused.contains(id))
}

const PAGE_CHANGED_AFTER_PREVIEW: &str =
    "A page changed after the preview. Propose the change again.";

impl std::fmt::Display for PlanOutOfDate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for PlanOutOfDate {}

/// When Apply finds the set of tools a plan skips changed since the preview.
pub(crate) const SKIPPED_CHANGED_AFTER_PREVIEW: &str =
    "A tool was reviewed after this preview, so the change must be proposed again.";

/// A change that could only reach a tool that needs review.
#[derive(Debug)]
struct NeedsReviewFirst(String);

impl std::fmt::Display for NeedsReviewFirst {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for NeedsReviewFirst {}

/// What a plan's yes is bound to: the person's rules and the files the plan
/// writes. It leaves out the lines Wenlan generates and the bytes of each
/// write, which a background sync rewrites (a new Space rule, a folder
/// mapping) without touching anything the person was shown. The apply re-reads
/// the files and refuses when what the person was shown changed.
#[derive(Serialize)]
struct PlanBinding<'a> {
    shared: &'a str,
    overlays: &'a BTreeMap<String, String>,
    unenrolled_overlays: &'a BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    kept_own_rule_files: &'a BTreeSet<String>,
    overrides: &'a BTreeMap<String, LocalText>,
    read_when_needed: &'a BTreeMap<String, ReadWhenNeeded>,
    codex_sync_replaced: bool,
    claude_imported_rules: &'a Option<BTreeSet<String>>,
    page_rules: PageRulesState,
    pages: Option<&'a PagePlan>,
    origins: &'a [PersonalRuleLayerOrigins],
    history: &'a [String],
    authored: &'a BTreeMap<PathBuf, restore_rules::AuthoredRules>,
    changes: &'a [wenlan_types::personal_rules::PersonalRulePlanChange],
    proposer: &'a Option<String>,
    writes: Vec<&'a Path>,
    blocked: &'a [String],
    /// Only which tools are skipped: a reason's wording is not part of the yes.
    skipped: Vec<&'a str>,
    unmanaged: &'a [String],
}

/// Tools whose rule file has a tool edit waiting on its scope card.
fn tools_with_open_scope_cards(manifest: &Manifest) -> BTreeSet<&'static str> {
    manifest
        .current_scope_reviews()
        .filter_map(|review| {
            PERSONAL_TARGETS
                .iter()
                .find(|target| review.path == Path::new(target.rules.destination))
                .map(|target| target.id)
        })
        .collect()
}

/// Name the tool when a plan's edit clashes with its own edit: the open card
/// to answer, or the kept edit in the way. A kept edit names every tool whose
/// kept edit clashes, so the person sees all of them at once. Any other
/// failure keeps its own reason.
fn open_card_conflict(
    waiting_cards: &BTreeSet<&'static str>,
    target: &str,
    error: &anyhow::Error,
    clashes: impl Fn(&str) -> bool,
) -> Option<anyhow::Error> {
    error.downcast_ref::<wenlan_core::rulesync_personal::RuleTextConflict>()?;
    fn name(id: &str) -> &str {
        personal_target(id).map_or(id, |item| item.tool.display_name())
    }
    if waiting_cards.contains(target) {
        return Some(anyhow::anyhow!(refusal::conflicts_with_open_card(name(
            target
        ))));
    }
    let mut tools = vec![name(target)];
    tools.extend(
        PERSONAL_TARGETS
            .iter()
            .filter(|other| {
                other.id != target && !waiting_cards.contains(other.id) && clashes(other.id)
            })
            .map(|other| other.tool.display_name()),
    );
    Some(anyhow::anyhow!(refusal::same_lines_as_tool_edit(&tools)))
}

/// Whether a tool's rule text can't be built from this master because its
/// kept edit clashes with the shared change.
fn text_clashes(master: &PersonalMaster, target: &str, generated: &[String], home: &Path) -> bool {
    master.overrides.contains_key(target)
        && master
            .rule_text(target, generated, home)
            .err()
            .is_some_and(|error| {
                error
                    .downcast_ref::<wenlan_core::rulesync_personal::RuleTextConflict>()
                    .is_some()
            })
}

fn settled(manifest: &Manifest) -> Result<()> {
    ensure!(
        manifest.pending.is_empty()
            && manifest.stages.is_empty()
            && manifest.rule_share.is_none()
            && manifest.extension_paths.is_empty()
            && manifest.settings_batch.is_none()
            && manifest.recovery_issues.is_empty()
            && manifest.personal_rule_journal.is_none(),
        "{}",
        refusal::SETUP_WRITE_PENDING
    );
    Ok(())
}

impl Setup {
    #[cfg(test)]
    fn prepare_rule_plan(
        &self,
        manifest: &Manifest,
        edits: &[PersonalRuleEdit],
        generated: &crate::skill_grow::ToolFileLines,
        proposer: Option<String>,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<Prepared> {
        self.prepare_plan(
            manifest,
            PlanEdits {
                edits,
                pages: None,
                restore: None,
                skip_also: false,
                by_wenlan: false,
            },
            generated,
            proposer,
            render,
        )
    }

    fn prepare_plan(
        &self,
        manifest: &Manifest,
        request: PlanEdits<'_>,
        generated: &crate::skill_grow::ToolFileLines,
        proposer: Option<String>,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<Prepared> {
        settled(manifest)?;
        // A tool edit waiting on its scope card is already in that tool. The
        // plan builds on it and leaves the card open, so one unanswered card
        // does not stop every rule change.
        let waiting_cards = tools_with_open_scope_cards(manifest);
        let current_master = materialize_confirmed_tool_overrides(manifest, &self.home);
        // A tool that keeps its own version of its rule file is not updated
        // by Wenlan, so its own layer can't be changed here.
        if let Some(tool) = request.edits.iter().find_map(|edit| match &edit.layer {
            // A restore repeats every tool layer; one that keeps the text as
            // it is changes nothing and passes.
            PersonalRuleLayer::Tool { tool }
                if current_master.kept_own_rule_files.contains(tool)
                    && current_master.overlays.get(tool).map_or("", String::as_str)
                        != if edit.remove { "" } else { edit.text.as_str() } =>
            {
                Some(tool)
            }
            _ => None,
        }) {
            let name = personal_target(tool).map_or(tool.as_str(), |item| item.tool.display_name());
            bail!(refusal::tool_keeps_own_version(
                name,
                personal_target(tool).map(|item| item.agent)
            ));
        }
        let page_edit;
        let mut page_origins = None;
        let edits = if let Some(pages) = request.pages {
            let (text, mut origins) = pages.prepare(manifest)?;
            if request.by_wenlan {
                applied::made_by_wenlan(&mut origins);
            }
            page_origins = Some(origins);
            page_edit = [PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text,
                remove: false,
            }];
            &page_edit
        } else {
            request.edits
        };
        let mut changes = if request.pages.is_some() || request.restore.is_some() {
            personal_rule_edit_diffs(&current_master, edits)?
        } else {
            preview_personal_rule_edits(&current_master, edits)?
        };
        if let Some(version) = request.restore {
            for rule in &version.rules {
                let kept = matches!(&rule.layer, PersonalRuleLayer::Tool { tool }
                    if current_master.kept_own_rule_files.contains(tool));
                if kept || changes.iter().any(|change| change.layer == rule.layer) {
                    continue;
                }
                let current = show_layer_text(manifest, &self.home, &rule.layer, true)?;
                if current.text == rule.text && current.origins != rule.origins {
                    changes.push(provenance_change(rule.layer.clone(), &rule.text));
                }
            }
            ensure!(!changes.is_empty(), "There are no rule changes to propose.");
        }
        if let Some(origins) = &page_origins {
            if changes.is_empty()
                && (request.pages.is_some_and(PagePlan::is_merge)
                    || origin_lines(manifest, &PersonalRuleLayer::Shared, &current_master.shared)?
                        != *origins)
            {
                changes.push(provenance_change(
                    PersonalRuleLayer::Shared,
                    &current_master.shared,
                ));
            }
        }
        let mut next_master = current_master.clone();
        let mut changed_tools = BTreeSet::new();
        let mut shared_changed = false;
        let mut items_changed = BTreeSet::new();
        for change in &changes {
            match &change.layer {
                PersonalRuleLayer::ReadWhenNeeded { name } => {
                    next_master.set_read_when_needed(name, &change.after)?;
                    items_changed.insert(name.clone());
                }
                PersonalRuleLayer::Shared => {
                    next_master.shared.clone_from(&change.after);
                    shared_changed = true;
                }
                PersonalRuleLayer::Tool { tool } => {
                    if !next_master.enrolls_target(tool) {
                        next_master.unenrolled_overlays.insert(tool.clone());
                    }
                    next_master
                        .overlays
                        .insert(tool.clone(), change.after.clone());
                    changed_tools.insert(tool.clone());
                }
            }
        }
        super::drop_spacing_overrides_in_the_way(&mut next_master, &self.home, &waiting_cards);

        // A merge moves the page lines into shared now; the lines still
        // generated after it (conversation preferences) keep being delivered.
        let delivery_state = if request.pages.is_some_and(PagePlan::is_merge) {
            PageRulesState::Merged
        } else {
            manifest.page_rules
        };
        let delivery_generated = &delivery_state.legacy_rules(&next_master.shared, generated);
        let root = self.home_files()?;
        let mut worktrees = DeliveryWorktrees::new(&self.home)?;
        let mut operations = Vec::new();
        let mut blocked = Vec::new();
        let mut skipped = Vec::new();
        let mut also_does = Vec::new();
        let mut stuck: Option<BTreeMap<PathBuf, (Option<RulesSetupCode>, String)>> = None;
        // The reason and step its Rules page row or card shows. A file the
        // inspection can't explain (or an inspection that fails) gets the
        // generic reason, never a refused plan.
        let stuck_reason =
            |stuck: &mut Option<BTreeMap<PathBuf, (Option<RulesSetupCode>, String)>>,
             path: &PathBuf| {
                stuck
                    .get_or_insert_with(|| {
                        super::stuck_rule_files(&self.home, &self.data, &root, manifest)
                            .unwrap_or_default()
                    })
                    .get(path)
                    .cloned()
                    .unwrap_or_else(|| (None, super::changed_rule_file_note(path)))
            };
        let mut next_authored = manifest.authored_rules.clone();
        // The file must still be exactly what Wenlan last saw, so a newer
        // hand edit is never overwritten. An observed edit is fine only when
        // its scope card is what is waiting.
        let is_stuck = |path: &PathBuf, receipt: &Delivery, target: &str| {
            let expected = receipt.observed.as_ref().unwrap_or(&receipt.delivered);
            (receipt.observed.is_some() && !waiting_cards.contains(target))
                || !root
                    .read(path, false)
                    .is_ok_and(|snapshot| snapshot == *expected)
                || snapshot_has_credentials(expected)
        };
        // A rule file changes when its pointers do, even if no text of its own does.
        let pointer_changed: BTreeSet<_> = PERSONAL_TARGETS
            .iter()
            .filter(|target| {
                current_master.read_when_needed_pointers(target.id, &self.home)
                    != next_master.read_when_needed_pointers(target.id, &self.home)
            })
            .map(|target| target.id)
            .collect();
        // A legacy override can be folded by this plan even when its tool is
        // not being delivered. Preserve its old donor before normalizing it.
        for (path, receipt) in manifest.active_deliveries() {
            if !matches!(receipt.kind, Kind::Rule { .. }) {
                continue;
            }
            let expected = receipt.observed.as_ref().unwrap_or(&receipt.delivered);
            match restore_rules::AuthoredRules::for_tool_edit(manifest, path, expected)? {
                Some(authored) => {
                    next_authored.insert(path.clone(), authored);
                }
                None => {
                    next_authored.remove(path);
                }
            }
        }
        for (path, authored) in &next_authored {
            let Some(Delivery {
                kind: Kind::Rule { target, .. },
                ..
            }) = manifest.delivered.get(path)
            else {
                continue;
            };
            let before =
                current_master.rule_text(target, crate::skill_grow::AUTHORED_ONLY, &self.home)?;
            let after = next_master
                .rule_text(target, crate::skill_grow::AUTHORED_ONLY, &self.home)
                .map_err(|error| {
                    open_card_conflict(&waiting_cards, target, &error, |other| {
                        text_clashes(
                            &next_master,
                            other,
                            crate::skill_grow::AUTHORED_ONLY,
                            &self.home,
                        )
                    })
                    .unwrap_or(error)
                })?;
            for key in authored.line_keys().filter(|line| !line.trim().is_empty()) {
                if !before.lines().any(|line| line == key) || after.lines().any(|line| line == key)
                {
                    continue;
                }
                let added_elsewhere = next_master.overlays.iter().any(|(tool, overlay)| {
                    if tool == target {
                        return false;
                    }
                    let old = current_master.overlays.get(tool).map_or("", String::as_str);
                    overlay.lines().filter(|line| *line == key).count()
                        > old.lines().filter(|line| *line == key).count()
                });
                ensure!(
                    !added_elsewhere,
                    "A rule moving between tools has an unclear donor origin. The rules were left unchanged."
                );
            }
        }
        // An item whose body cannot be delivered gets no pointer in any tool.
        let held = read_when_needed::plan(&root, manifest, &next_master, None)?.refused_names();
        let pointing_master = read_when_needed::pointing_to_bodies(&next_master, &held);
        for (path, receipt) in manifest.active_deliveries() {
            let Kind::Rule { target, .. } = &receipt.kind else {
                continue;
            };
            if !shared_changed
                && !changed_tools.contains(target)
                && !pointer_changed.contains(target.as_str())
            {
                continue;
            }
            let target_name =
                personal_target(target).map_or(target.as_str(), |item| item.tool.display_name());
            let expected = receipt.observed.as_ref().unwrap_or(&receipt.delivered);
            // A rule file removed outside Wenlan loses nothing by being put
            // back, so Apply writes it with the change, over its absence, as
            // the card's "put it back" answer does (UX-SKILL-40). "Apply
            // without these" skips it like any other tool that needs review.
            // Only the file is gone: its folder is still there and no edit
            // card waits on it (a removed folder means the tool was removed).
            let put_back = !request.skip_also
                && is_stuck(path, receipt, target)
                && !waiting_cards.contains(target.as_str())
                && stuck_reason(&mut stuck, path).0 == Some(RulesSetupCode::RuleFileRemoved)
                && self.home.join(path).parent().is_some_and(Path::is_dir)
                && root
                    .read(path, false)
                    .is_ok_and(|snapshot| snapshot == Snapshot::Absent);
            // What the tool's file gets, or why the change is held for it. A
            // tool that needs review is not asked: its file stays as it is.
            let authored_before = next_authored.get(path).filter(|_| put_back).cloned();
            let built = if is_stuck(path, receipt, target) && !put_back {
                None
            } else {
                Some((|| -> Result<Result<Pending, String>> {
                    let source_text = pointing_master
                        .rule_text(target, delivery_generated, &self.home)
                        .map_err(|error| {
                            open_card_conflict(&waiting_cards, target, &error, |other| {
                                text_clashes(
                                    &pointing_master,
                                    other,
                                    delivery_generated,
                                    &self.home,
                                )
                            })
                            .unwrap_or_else(|| {
                                anyhow::anyhow!(
                                    "{target_name}: the rule change conflicts with a local edit."
                                )
                            })
                        })?;
                    if let Some(authored) = next_authored.get_mut(path) {
                        *authored = authored.for_plan(
                            &source_text,
                            &manifest.master.shared,
                            &next_master.shared,
                            current_master
                                .overlays
                                .get(target)
                                .map_or("", String::as_str),
                            next_master.overlays.get(target).map_or("", String::as_str),
                        )?;
                    }
                    let output = render(target, &source_text).map_err(|_| {
                        anyhow::anyhow!("Could not render rules for {target_name}.")
                    })?;
                    let bytes = output.get(path).with_context(|| {
                        format!(
                            "Could not render the managed file {} for {target_name}.",
                            path.display()
                        )
                    })?;
                    let desired = with_bytes(expected, bytes.clone());
                    if snapshot_has_credentials(&desired) {
                        return Ok(Err(format!(
                            "{target_name}: the rendered rules may contain a credential."
                        )));
                    }
                    if expected != &desired {
                        if let Some(reason) =
                            worktrees.unreviewed(path, &manifest.worktree_writes)?
                        {
                            return Ok(Err(format!("{target_name}: {reason}")));
                        }
                    }
                    Ok(Ok(Pending {
                        path: path.clone(),
                        seen: if put_back {
                            Snapshot::Absent
                        } else {
                            expected.clone()
                        },
                        desired,
                        kind: Some(Kind::rule(
                            &pointing_master,
                            target,
                            delivery_generated,
                            source_text,
                            &self.home,
                        )),
                        allow_link: false,
                    }))
                })())
            };
            let operation = match built {
                Some(Ok(Ok(operation))) => Some(operation),
                // A file that cannot be put back with the change is skipped
                // and listed, as it was before the step existed.
                Some(_) if put_back => {
                    if let (Some(authored), Some(before)) =
                        (next_authored.get_mut(path), authored_before)
                    {
                        *authored = before;
                    }
                    None
                }
                Some(Ok(Err(reason))) => {
                    blocked.push(reason);
                    continue;
                }
                Some(Err(error)) => return Err(error),
                None => None,
            };
            // A tool that needs review is left as it is and listed with the
            // reason and step its Rules page row shows; the others still
            // get the change (skip and list).
            let Some(operation) = operation else {
                let (reason_code, reason) = stuck_reason(&mut stuck, path);
                // Its file stays as it is, but its record still follows the
                // shared rules, so a shared line it once added and the plan
                // removes stays known to later plans and to its own card.
                // Its refusal is kept: it fires only on a record whose shared
                // lines are already unclear, the same check a tool that gets
                // the change runs (`for_plan`), and skipping it would leave a
                // record every later plan refuses on.
                if let Some(authored) = next_authored.get_mut(path) {
                    authored.remove_deleted_shared(&manifest.master.shared, &next_master.shared)?;
                }
                skipped.push(SkippedTool {
                    tool: target.clone(),
                    reason,
                    reason_code,
                });
                continue;
            };
            // The step is listed only once its write is part of the plan.
            if put_back {
                let (reason_code, reason) = stuck_reason(&mut stuck, path);
                also_does.push(AlsoStep {
                    tool: target.clone(),
                    kind: AlsoStepKind::PutBackRemovedFile,
                    line: format!(
                        "{target_name}: puts back {} (it was removed outside Wenlan)",
                        path.strip_prefix(&self.home).unwrap_or(path).display()
                    ),
                    reason,
                    reason_code,
                    skipped_before: skipped.len(),
                });
            }
            operations.push(operation);
        }
        let mut bodies = read_when_needed::Bodies::default();
        if !items_changed.is_empty() {
            bodies = read_when_needed::plan(&root, manifest, &next_master, Some(&items_changed))?;
            blocked.extend(bodies.refused.iter().map(|(_, reason)| reason.clone()));
        }
        let tool_operations = std::mem::take(&mut operations);
        operations = with_missing_parents(&root, bodies.writes, None)?;
        operations.extend(tool_operations);
        operations.extend(bodies.removals);
        let item_applies = |name: &str, target: &str| {
            next_master
                .read_when_needed
                .get(name)
                .or_else(|| current_master.read_when_needed.get(name))
                .is_some_and(|item| item.applies_to(target))
        };
        for change in &mut changes {
            change.affected_tools = manifest
                .active_deliveries()
                .filter_map(|(_, receipt)| match &receipt.kind {
                    // A skipped tool doesn't get this change now.
                    Kind::Rule { target, .. }
                        if skipped.iter().any(|skipped| skipped.tool == *target) =>
                    {
                        None
                    }
                    Kind::Rule { target, .. }
                        if matches!(change.layer, PersonalRuleLayer::Shared)
                            || matches!(&change.layer, PersonalRuleLayer::Tool { tool } if tool == target)
                            || matches!(&change.layer, PersonalRuleLayer::ReadWhenNeeded { name } if item_applies(name, target)) =>
                    {
                        Some(target.clone())
                    }
                    _ => None,
                })
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
        }
        // A change that could only reach a tool that needs review, or one to
        // a read-when-needed item that tool points to (it would read the new
        // body, or lose it, with its file left as it is), is refused with
        // that tool's reason and step.
        let mut needs_steps = false;
        for (path, receipt) in manifest.active_deliveries() {
            let Kind::Rule { target, .. } = &receipt.kind else {
                continue;
            };
            let reaches = changes.iter().any(|change| match &change.layer {
                PersonalRuleLayer::Tool { tool } => tool == target,
                PersonalRuleLayer::ReadWhenNeeded { name } => {
                    current_master
                        .read_when_needed
                        .get(name)
                        .is_some_and(|item| item.applies_to(target))
                        || next_master
                            .read_when_needed
                            .get(name)
                            .is_some_and(|item| item.only.iter().any(|tool| tool == target))
                }
                PersonalRuleLayer::Shared => false,
            });
            if !reaches {
                continue;
            }
            let reason = match skipped.iter().find(|skipped| skipped.tool == *target) {
                Some(skipped) => skipped.reason.clone(),
                // Only its step lets the change reach it: without the step
                // this is the refusal below.
                None if also_does.iter().any(|step: &AlsoStep| step.tool == *target) => {
                    needs_steps = true;
                    continue;
                }
                None if is_stuck(path, receipt, target) => stuck_reason(&mut stuck, path).1,
                None => continue,
            };
            let name =
                personal_target(target).map_or(target.as_str(), |item| item.tool.display_name());
            return Err(NeedsReviewFirst(format!(
                "{name} needs review first, so this change can't reach it. {reason}"
            ))
            .into());
        }
        // A shared change that no tool would get (every tool it reaches needs
        // review) is refused the same way, with each tool's reason and step,
        // and any tool held for another reason (`blocked`) named too.
        let any_tool_gets_it = operations
            .iter()
            .any(|operation| matches!(operation.kind, Some(Kind::Rule { .. })));
        // The same question with the steps left out: their tools would be
        // skipped, so the change must reach some other tool.
        let gets_it_without_steps = operations.iter().any(|operation| {
            matches!(&operation.kind, Some(Kind::Rule { target, .. })
                if !also_does.iter().any(|step| step.tool == *target))
        });
        if shared_changed && !also_does.is_empty() && !gets_it_without_steps {
            needs_steps = true;
        }
        if shared_changed && !skipped.is_empty() && !any_tool_gets_it {
            let names: Vec<&str> = skipped
                .iter()
                .map(|skipped| {
                    personal_target(&skipped.tool)
                        .map_or(skipped.tool.as_str(), |target| target.tool.display_name())
                })
                .collect();
            let message = match names.as_slice() {
                [one] => format!(
                    "{one} needs review first, so this change can't reach any tool. {}",
                    skipped[0].reason
                ),
                [rest @ .., last] => {
                    let reasons = skipped
                        .iter()
                        .map(skipped_tool_reason)
                        .collect::<Vec<_>>()
                        .join(" ");
                    format!(
                        "{} and {last} need review first, so this change can't reach any tool. {reasons}",
                        rest.join(", ")
                    )
                }
                [] => unreachable!("skipped is not empty"),
            };
            let message = std::iter::once(message)
                .chain(blocked.iter().cloned())
                .collect::<Vec<_>>()
                .join(" ");
            return Err(NeedsReviewFirst(message).into());
        }
        let mut unmanaged = BTreeSet::new();
        for change in &changes {
            match &change.layer {
                PersonalRuleLayer::Tool { tool } if change.affected_tools.is_empty() => {
                    unmanaged.insert(tool.clone());
                }
                PersonalRuleLayer::ReadWhenNeeded { name } => {
                    let item = next_master
                        .read_when_needed
                        .get(name)
                        .or_else(|| current_master.read_when_needed.get(name));
                    unmanaged.extend(
                        item.into_iter()
                            .flat_map(|item| &item.only)
                            .filter(|tool| !change.affected_tools.contains(tool))
                            .cloned(),
                    );
                }
                _ => {}
            }
        }
        if shared_changed {
            for tool in &manifest.master.unenrolled_overlays {
                if !changes
                    .iter()
                    .any(|change| change.affected_tools.contains(tool))
                {
                    unmanaged.insert(tool.clone());
                }
            }
        }
        let unmanaged: Vec<_> = unmanaged
            .into_iter()
            .filter(|tool| !skipped.iter().any(|skipped| skipped.tool == *tool))
            .collect();
        let kept_tools: Vec<_> = if shared_changed || !items_changed.is_empty() {
            current_master.kept_own_rule_files.iter().cloned().collect()
        } else {
            Vec::new()
        };
        let binding = PlanBinding {
            shared: &manifest.master.shared,
            overlays: &manifest.master.overlays,
            unenrolled_overlays: &manifest.master.unenrolled_overlays,
            kept_own_rule_files: &manifest.master.kept_own_rule_files,
            overrides: &manifest.master.overrides,
            read_when_needed: &manifest.master.read_when_needed,
            codex_sync_replaced: manifest.master.codex_sync_replaced,
            claude_imported_rules: &manifest.master.claude_imported_rules,
            page_rules: manifest.page_rules,
            pages: request.pages,
            origins: &manifest.personal_rule_origins,
            history: &manifest.personal_rule_history,
            authored: &manifest.authored_rules,
            changes: &changes,
            proposer: &proposer,
            writes: operations
                .iter()
                .map(|operation| operation.path.as_path())
                .collect(),
            blocked: &blocked,
            skipped: skipped
                .iter()
                .map(|skipped| skipped.tool.as_str())
                .collect(),
            unmanaged: &unmanaged,
        };
        // Named after the version that made it: another version may bind
        // other things, so its fingerprints can't be compared.
        let signature = format!("{SIGNED_BY}{}", fingerprint(&binding)?);
        Ok(Prepared {
            plan: PersonalRulePlan {
                id: String::new(),
                expires_at: 0,
                proposer,
                changes,
                blocked_tools: blocked,
                skipped_tools: skipped,
                also_does,
                needs_steps,
                unmanaged_tools: unmanaged,
                kept_tools,
                page_merge: request.pages.and_then(PagePlan::preview),
                removes_heading: request.pages.is_some_and(PagePlan::is_heading_drop),
                base_changed: false,
                base_conflict: false,
                told: None,
                applied: false,
                undo_code: None,
            },
            operations,
            next_master,
            next_authored,
            signature,
            page_origins,
        })
    }
}

fn provenance_change(
    layer: PersonalRuleLayer,
    text: &str,
) -> wenlan_types::personal_rules::PersonalRulePlanChange {
    wenlan_types::personal_rules::PersonalRulePlanChange {
        layer,
        before: text.into(),
        after: text.into(),
        diff: String::new(),
        affected_tools: Vec::new(),
    }
}

pub(super) fn rendering_setup() -> Result<Setup> {
    let setup = Setup::system()?;
    let has_rule_destinations = setup.load_if_present()?.is_some_and(|manifest| {
        manifest
            .active_deliveries()
            .any(|(_, delivery)| matches!(delivery.kind, Kind::Rule { .. }))
    });
    if has_rule_destinations {
        setup.ready()
    } else {
        Ok(setup)
    }
}

pub(crate) fn server_error(error: anyhow::Error) -> ServerError {
    if let Some(gone) = error.downcast_ref::<super::rule_line_share::NoLongerListed>() {
        return gone.reply();
    }
    if let Some(credential) =
        error.downcast_ref::<wenlan_core::rulesync_rule_plan::PersonalRuleCredential>()
    {
        let layer = match &credential.layer {
            PersonalRuleLayer::Shared => "shared".to_owned(),
            PersonalRuleLayer::Tool { tool } => tool.clone(),
            PersonalRuleLayer::ReadWhenNeeded { name } => format!("read-when-needed:{name}"),
        };
        return ServerError::Conflict(format!(
            "personal_rule_credential: layer={layer} line={}",
            credential.line
        ));
    }
    // A bounded wait or render that ran out with nothing around it was
    // refused before anything was written: the fixed words say so. One
    // with context (a step that already saved a page, say) keeps that
    // context, which tells what did and did not change.
    if error.chain().count() == 1 {
        if let Some(fixed) = ran_out(&error) {
            return ServerError::Conflict(fixed.to_owned());
        }
    }
    ServerError::Conflict(format!("{error:#}"))
}

/// The fixed reason for a bounded wait or render that ran out anywhere in
/// `error`, if one did.
fn ran_out(error: &anyhow::Error) -> Option<&'static str> {
    if error.downcast_ref::<super::RulesBusy>().is_some() {
        Some(refusal::RULES_BUSY)
    } else if error
        .downcast_ref::<wenlan_core::rulesync_renderer::RenderTooSlow>()
        .is_some()
    {
        Some(refusal::RENDER_TOO_SLOW)
    } else {
        None
    }
}

/// [`server_error`] for a step that writes no rule (a propose, a preview):
/// a wait or render that ran out is the fixed reason, however deep.
pub(super) fn preview_error(error: anyhow::Error) -> ServerError {
    match ran_out(&error) {
        Some(fixed) => ServerError::Conflict(fixed.to_owned()),
        None => server_error(error),
    }
}

pub(super) async fn show(
    axum::extract::State(state): axum::extract::State<SharedState>,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<crate::page_routes::ToolReadQuery>,
    Json(request): Json<PersonalRuleShowRequest>,
) -> Result<Json<PersonalRuleShow>, ServerError> {
    require_local_reader(&headers)?;
    let layer = canonical_layer(request.layer).map_err(server_error)?;
    let shown = tokio::task::spawn_blocking(move || {
        let setup = Setup::system()?;
        show_for_setup(&setup, &layer)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)?;
    if query.read && !crate::memory_routes::caller_is_person(&headers) {
        let tool = crate::memory_routes::extract_agent_name(&headers, None);
        let detail = serde_json::json!({"layer": shown.layer}).to_string();
        let db = {
            let state = state.read().await;
            state.db.clone()
        };
        if let Some(db) = db {
            if let Err(error) = db
                .record_tool_read(&tool, "personal_rules_read", &[], &detail)
                .await
            {
                tracing::warn!(%error, "could not record personal rules read");
            }
        }
    }
    Ok(Json(shown))
}

pub(super) fn show_for_setup(setup: &Setup, layer: &PersonalRuleLayer) -> Result<PersonalRuleShow> {
    let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
    let mut shown = show_layer(&manifest, &setup.home, layer)?;
    // Web apps suggest only the shared rules; other layers carry none.
    if matches!(layer, PersonalRuleLayer::Shared) {
        shown.last_suggestion = super::web_suggestions::rules_state(setup)?;
    }
    Ok(shown)
}

/// The shared rules as a reader sees them now, and their `version`.
pub(super) fn shared_rules_now(setup: &Setup) -> Result<(String, String)> {
    let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
    let shown = show_layer(&manifest, &setup.home, &PersonalRuleLayer::Shared)?;
    Ok((shown.text, shown.version))
}

/// The shared rules' text when their `version` was `version`, from rule
/// history, newest first. `None` when history no longer holds that text.
pub(super) fn shared_rules_at(setup: &Setup, version: &str) -> Result<Option<String>> {
    let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
    for id in manifest.personal_rule_history.iter().rev() {
        let kept = match read_version(setup, &manifest, id) {
            Ok(kept) => kept,
            Err(error) => {
                tracing::warn!(%error, "[rules] skipped an unreadable rule history version");
                continue;
            }
        };
        let shared = kept
            .rules
            .into_iter()
            .find(|rule| matches!(rule.layer, PersonalRuleLayer::Shared));
        if let Some(rule) = shared {
            if sync_version(Sha256::new_with_prefix(rule.text.as_bytes())) == version {
                return Ok(Some(rule.text));
            }
        }
    }
    Ok(None)
}

/// Ids of every plan still waiting for the person.
pub(super) fn waiting_plan_ids(setup: &Setup) -> Result<BTreeSet<String>> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    Ok(load_plans(setup)?.0.into_keys().collect())
}

/// Remove one waiting plan, if it is still there.
pub(super) fn discard_plan(setup: &Setup, id: &str) -> Result<()> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    if plans.remove(id).is_some() {
        save_plans(setup, &plans, &seen)?;
    }
    Ok(())
}

/// How a web app's rules edit relates to Wenlan's text today.
pub(super) struct WebRuleBase<'a> {
    /// The version of today's rules the edit was checked against.
    pub(super) ours_version: &'a str,
    pub(super) changed: bool,
    pub(super) conflict: bool,
}

/// Stage a web app's replacement of the shared rules as a plan that waits
/// for the person and never expires. `proposer` is the app's name.
pub(super) fn web_rule_plan(
    setup: &Setup,
    base: WebRuleBase<'_>,
    text: String,
    proposer: String,
    generated: &crate::skill_grow::ToolFileLines,
    render: &impl Fn(&str, &str) -> Result<SkillFiles>,
) -> Result<PersonalRulePlan> {
    let _lock = setup.lock_quick()?;
    // The text the suggestion was checked against must still be today's.
    if shared_rules_now(setup)?.1 != base.ours_version {
        return Err(super::web_suggestions::WebRefusal::CHANGED_MEANWHILE.into());
    }
    let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
    let edits = vec![PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text,
        remove: false,
    }];
    let mut prepared = setup.prepare_plan(
        &manifest,
        PlanEdits {
            edits: &edits,
            pages: None,
            restore: None,
            skip_also: false,
            by_wenlan: false,
        },
        generated,
        Some(proposer),
        render,
    )?;
    prepared.plan.base_changed = base.changed;
    prepared.plan.base_conflict = base.conflict;
    prepared.plan.expires_at = NEVER_EXPIRES;
    remember_plan(setup, prepared, edits, None, None, false)
}

pub(super) async fn overview(
    headers: HeaderMap,
) -> Result<Json<PersonalRulesOverview>, ServerError> {
    require_local_reader(&headers)?;
    tokio::task::spawn_blocking(move || {
        let setup = Setup::system()?;
        let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
        anyhow::Ok(rules_overview(&manifest, &setup.home))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

/// Shared rules plus each tool's own lines, in the order the tools are known.
/// A tool whose own lines are only a generated comment is left out. Each
/// tile carries who set it: its newest known line.
fn rules_overview(manifest: &Manifest, home: &Path) -> PersonalRulesOverview {
    let master = materialize_confirmed_tool_overrides(manifest, home);
    let newest_of = |layer: PersonalRuleLayer, text: &str| {
        newest(origin_lines(manifest, &layer, text).unwrap_or_default())
    };
    let tools = PERSONAL_TARGETS
        .iter()
        .filter_map(|target| {
            let text = master.overlays.get(target.id)?;
            has_readable_lines(text).then(|| PersonalRuleToolText {
                tool: target.agent.to_owned(),
                text: text.clone(),
                origin: newest_of(
                    PersonalRuleLayer::Tool {
                        tool: target.id.to_owned(),
                    },
                    text,
                ),
            })
        })
        .collect();
    let shared_lines =
        origin_lines(manifest, &PersonalRuleLayer::Shared, &master.shared).unwrap_or_default();
    PersonalRulesOverview {
        shared_origins: group_origins(&master.shared, shared_lines),
        shared: master.shared.clone(),
        tools,
        read_when_needed: master
            .read_when_needed
            .iter()
            .map(|(name, item)| PersonalRuleReadWhenNeeded {
                name: name.clone(),
                when: item.when.clone(),
                only: item.only.iter().cloned().collect(),
                path: home.join(read_when_needed_path(name)).display().to_string(),
                body: item.body.clone(),
                origin: newest_of(
                    PersonalRuleLayer::ReadWhenNeeded { name: name.clone() },
                    &item.document(),
                ),
            })
            .collect(),
    }
}

/// The newest known origin of some lines (see [`newest_origin`]).
fn newest(lines: Vec<Option<PersonalRuleOrigin>>) -> Option<PersonalRuleOrigin> {
    newest_origin(lines.iter().flatten())
}

/// The newest known origin of each group of the shared rules, by the `##`
/// heading the Rules page names its tile by (null for the lines before the
/// first heading). A heading inside a fenced code block is text.
fn group_origins(
    text: &str,
    lines: Vec<Option<PersonalRuleOrigin>>,
) -> Vec<wenlan_types::personal_rules::PersonalRuleGroupOrigin> {
    let mut groups: Vec<(Option<String>, Vec<Option<PersonalRuleOrigin>>)> =
        vec![(None, Vec::new())];
    let mut fence: Option<(char, usize)> = None;
    for (line, origin) in text.split_inclusive('\n').zip(lines) {
        let trimmed = line.trim_start();
        let marker = trimmed
            .chars()
            .next()
            .filter(|ch| matches!(ch, '`' | '~'))
            .map(|ch| (ch, trimmed.chars().take_while(|next| *next == ch).count()))
            .filter(|(_, count)| *count >= 3);
        match (fence, marker) {
            (Some((open, length)), Some((ch, count))) if ch == open && count >= length => {
                fence = None;
            }
            (Some(_), _) => {}
            (None, Some(marker)) => fence = Some(marker),
            (None, None) => {
                if let Some(heading) = line.strip_prefix("## ") {
                    groups.push((Some(heading.trim().to_owned()), Vec::new()));
                }
            }
        }
        if let Some((_, group)) = groups.last_mut() {
            group.push(origin);
        }
    }
    groups
        .into_iter()
        .filter_map(|(heading, lines)| {
            newest(lines).map(
                |origin| wenlan_types::personal_rules::PersonalRuleGroupOrigin { heading, origin },
            )
        })
        .collect()
}

fn has_readable_lines(text: &str) -> bool {
    let mut rest = text;
    let mut visible = String::new();
    while let Some(start) = rest.find("<!--") {
        visible.push_str(&rest[..start]);
        rest = rest[start..]
            .find("-->")
            .map_or("", |end| &rest[start + end + 3..]);
    }
    visible.push_str(rest);
    !visible.trim().is_empty()
}

pub(super) async fn propose(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(also): Query<AlsoQuery>,
    Json(request): Json<PersonalRuleProposeRequest>,
) -> Result<Json<PersonalRulePlan>, ServerError> {
    require_local_reader(&headers)?;
    let tool = proposer(&headers)?;
    // An AI tool's change goes on by itself and is told after, with Undo
    // (UX-CHAT-19); what the person does themselves stays a plan to apply.
    let by_ai = ai_caller(&headers)
        && !headers
            .get_all(wenlan_types::requests::CALLER_HEADER)
            .iter()
            .any(|value| {
                value.as_bytes() == wenlan_types::requests::PERSON_CALLER_VALUE.as_bytes()
            });
    let started = std::time::Instant::now();
    tracing::info!(edits = request.edits.len(), "[rules] propose started");
    let generated = match tool_lines_within(&state, LIBRARY_WAIT).await {
        Ok(generated) => generated,
        Err(error) => {
            log_propose_end(started, &Err(error.to_string()));
            return Err(error);
        }
    };
    tracing::info!(
        elapsed_ms = started.elapsed().as_millis() as u64,
        "[rules] propose read the library"
    );
    // The end is logged in here: when the caller has stopped waiting, the
    // step still finishes (and may still hold a plan for review).
    let result = tokio::task::spawn_blocking(move || {
        let result = rendering_setup()
            .and_then(|setup| {
                let edits = keep_last_line_break(&setup, canonical_edits(request.edits)?)?;
                let other_reads = canonical_edits(request.other_reads)?;
                let build = || {
                    let waiting = waiting_plan_ids(&setup)?;
                    let plan = build_plan(
                        &setup,
                        edits.clone(),
                        request.shared_read.as_deref(),
                        &generated,
                        tool.clone(),
                        None,
                        also,
                    )?;
                    if newer_than_read(&plan, &other_reads) {
                        // The same change may already wait from another chat.
                        if !waiting.contains(&plan.id) {
                            discard_plan(&setup, &plan.id)?;
                        }
                        bail!(refusal::RULE_CHANGED_SINCE_READ);
                    }
                    Ok(plan)
                };
                let mut shared = (None, None);
                if by_ai {
                    shared.0 = shared_now(&setup);
                }
                let mut plan = build()?;
                if by_ai {
                    let session = RenderSession::new(&setup.binary);
                    let apply = |plan: &PersonalRulePlan| {
                        setup
                            .apply_ai_plan_blocking(
                                plan,
                                tool.as_deref(),
                                &generated,
                                &|name, text| setup.render_member_rule(&session, name, text),
                            )
                            .inspect_err(|_| {
                                // Without its answer to the tool the card would wait unseen.
                                if let Err(error) = discard_plan(&setup, &plan.id) {
                                    tracing::warn!(%error, "[rules] could not withdraw an unanswered AI change");
                                }
                            })
                    };
                    let mut outcome = apply(&plan);
                    // Another tool's change landed in between: go onto that text.
                    if outcome.is_err()
                        && request.shared_read.is_some()
                        && shared_now(&setup) != shared.0
                    {
                        plan = build()?;
                        outcome = apply(&plan);
                    }
                    let outcome = outcome?;
                    settle_ai(&setup, &mut plan, &outcome)?;
                    if plan.applied && plan.base_changed {
                        plan.told = plan.told.map(|told| format!("{told} {KEPT_NEWER}"));
                    }
                    shared.1 = shared_now(&setup);
                } else {
                    drop_older(&setup, &plan.id)?;
                }
                if let Err(error) = drop_refused(&setup, &plan) {
                    tracing::warn!(%error, "[rules] could not withdraw a refused change made again");
                }
                Ok((plan, shared))
            })
            .map_err(preview_error);
        log_propose_end(
            started,
            &result
                .as_ref()
                .map(|(plan, _)| plan.changes.len())
                .map_err(ToString::to_string),
        );
        result
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?;
    let (mut plan, (before, after)) = result?;
    // A change that went on by itself changes no team copy: say which copies
    // were left as they were (UX-RULE-SHARE-1).
    if plan.applied {
        let team = follow_to_team(
            &state,
            wenlan_core::shared_space::settings_path(),
            before,
            after,
            false,
        )
        .await;
        if !team.is_empty() {
            plan.told = Some(format!(
                "{} {}",
                plan.told.unwrap_or_default(),
                team.join(" ")
            ));
        }
    }
    Ok(Json(plan))
}

/// One line when a propose ends. A refusal's words are logged only when
/// they are one of the fixed reasons, which carry no rule text or path.
fn log_propose_end(started: std::time::Instant, result: &Result<usize, String>) {
    let elapsed_ms = started.elapsed().as_millis() as u64;
    match result {
        Ok(changes) => tracing::info!(elapsed_ms, changes, "[rules] propose finished"),
        Err(reason) => {
            let reason = reason
                .strip_prefix("Conflict: ")
                .unwrap_or(reason)
                .to_owned();
            let reason = if refusal::is_fixed(&reason) {
                reason
            } else {
                "other".to_owned()
            };
            tracing::info!(elapsed_ms, reason, "[rules] propose refused");
        }
    }
}

/// How long a rules step waits to read the library (the rules Wenlan writes
/// into tool files come from it) before it refuses instead of waiting on.
pub(crate) const LIBRARY_WAIT: Duration = Duration::from_secs(30);

/// One read of the library for a rules step, or [`refusal::RULES_BUSY`] once
/// `wait` has passed, so a busy library never holds a call open. Every such
/// read runs before the step writes anything; a step that already wrote
/// says so in its own context around this one.
pub(crate) async fn library_within<T>(
    wait: Duration,
    read: impl std::future::Future<Output = Result<T, ServerError>>,
) -> Result<T, ServerError> {
    match tokio::time::timeout(wait, read).await {
        Ok(read) => read,
        Err(_) => {
            tracing::warn!(
                wait_ms = wait.as_millis() as u64,
                "[rules] refused: reading the library took too long"
            );
            Err(ServerError::Conflict(refusal::RULES_BUSY.to_owned()))
        }
    }
}

/// [`crate::skill_grow::general_tool_rules`] within `wait`.
pub(crate) async fn tool_lines_within(
    state: &SharedState,
    wait: Duration,
) -> Result<crate::skill_grow::ToolFileLines, ServerError> {
    library_within(wait, crate::skill_grow::general_tool_rules(state)).await
}

/// [`crate::skill_grow::page_rules::merge_snapshot`] within [`LIBRARY_WAIT`].
pub(crate) async fn merge_snapshot_within(
    state: &SharedState,
) -> Result<PageRuleSnapshot, ServerError> {
    library_within(
        LIBRARY_WAIT,
        crate::skill_grow::page_rules::merge_snapshot(state),
    )
    .await
}

pub(super) async fn plan(
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Query(also): Query<AlsoQuery>,
) -> Result<Json<PersonalRulePlan>, ServerError> {
    require_local_reader(&headers)?;
    tokio::task::spawn_blocking(move || {
        let setup = Setup::system()?;
        Ok::<_, anyhow::Error>(also.shown(find_plan(&setup, &id, false)?.response))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

pub(super) async fn apply(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<PersonalRuleApplyRequest>,
) -> Result<Json<PersonalRuleVersion>, ServerError> {
    require_local_person(&headers)?;
    let answer = Answer {
        with_also: request.with_also,
        via: None,
    };
    apply_waiting(&state, request.plan_id, request.expected_plan, answer)
        .await
        .map(Json)
}

/// The one way a waiting plan takes effect: the person's yes in Wenlan
/// ([`apply`]) or their yes in the AI tool ([`ai_tool::answer`]), which
/// records `answered_via`. Only a yes in Wenlan itself changes the team's
/// copies of the person's shared rules; after a yes in an AI tool,
/// `version.team` names each copy left as it is.
async fn apply_waiting(
    state: &SharedState,
    plan_id: String,
    expected: Option<PersonalRulePlan>,
    answer: Answer,
) -> Result<PersonalRuleVersion, ServerError> {
    let setup = pages_setup().map_err(server_error)?;
    let held = find_plan(&setup, &plan_id, false).map_err(server_error)?;
    let _pages_lock = if held.pages.is_some() {
        Some(crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await)
    } else {
        None
    };
    let merge = match &held.pages {
        Some(PagePlan::Merge(_)) => Some(merge_snapshot_within(state).await?),
        Some(PagePlan::Change { snapshot, .. }) => {
            if !library_within(
                LIBRARY_WAIT,
                crate::skill_grow::page_rules::revisions_match(state, &snapshot.revisions),
            )
            .await?
            {
                // This plan can never apply as shown, so it leaves too.
                let changed = PlanOutOfDate(PAGE_CHANGED_AFTER_PREVIEW);
                let _ = setup.settle_plan::<()>(&plan_id, true, Err(changed.into()));
                return Err(ServerError::Conflict(PAGE_CHANGED_AFTER_PREVIEW.into()));
            }
            None
        }
        None => None,
    };
    let generated = tool_lines_within(state, LIBRARY_WAIT).await?;
    let (mut version, before, after) = tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let session = RenderSession::new(&setup.binary);
        let before = shared_now(&setup);
        let version = apply_and_settle_answered(
            &setup,
            &plan_id,
            expected.as_ref(),
            &generated,
            merge,
            answer,
            &|tool, text| setup.render_member_rule(&session, tool, text),
        )?;
        anyhow::Ok((version, before, shared_now(&setup)))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)?;
    // The team step syncs tool files, which takes the skills lock itself.
    drop(_pages_lock);
    let settings = wenlan_core::shared_space::settings_path();
    version.team = follow_to_team(state, settings, before, after, answer.changes_team()).await;
    Ok(version)
}

/// Said on a team's host when the person's shared rules could not be read
/// around an applied change, so no team copy followed it.
pub(crate) const TEAM_NOT_CHECKED: &str = "Wenlan could not check the team's copies of your shared rules just now, so none was changed. If you changed a shared rule, share it again to update the team's copy.";

/// The person's shared rules as they are now; `None` when they cannot be
/// read at once (another rules step holds the lock), and the answer says
/// no team copy was changed.
pub(super) fn shared_now(setup: &Setup) -> Option<String> {
    let _lock = setup.lock_quick().ok()?;
    setup.load_if_present().ok().map(|manifest| {
        manifest
            .map(|manifest| manifest.master.shared)
            .unwrap_or_default()
    })
}

/// On a team's host: the person's change to their own shared rules,
/// accepted in Wenlan itself (`follow`), reaches the team's copies that
/// still read as their earlier text (UX-RULE-SHARE-1), and a team project's
/// copy reaches this computer's checkouts at once. A change accepted in an
/// AI tool changes no team copy. One sentence per team page touched or
/// left.
pub(crate) async fn follow_to_team(
    state: &SharedState,
    settings: std::path::PathBuf,
    before: Option<String>,
    after: Option<String>,
    follow: bool,
) -> Vec<String> {
    let followed = tokio::task::spawn_blocking(move || match (before, after) {
        (Some(before), Some(after)) if before == after => Ok(Vec::new()),
        (Some(before), Some(after)) => Ok(wenlan_core::rulesync_team::follow_owner_edit(
            &settings, &before, &after, follow,
        )),
        // Not read: nothing followed, which is said on a team's host.
        _ => Err(wenlan_core::rulesync_team::hosts_a_team(&settings)),
    })
    .await
    .unwrap_or(Ok(Vec::new()));
    let followed = match followed {
        Ok(followed) => followed,
        Err(true) => return vec![TEAM_NOT_CHECKED.to_string()],
        Err(false) => return Vec::new(),
    };
    let projects = followed
        .iter()
        .any(|follow| follow.updated && follow.space != wenlan_core::rulesync_team::SPACE);
    if projects {
        let db = state.read().await.db.clone();
        let root = crate::repo_wiki_routes::page_root_of(state).await;
        if let Some(db) = db {
            crate::skill_grow::sync_rules_files_reporting(&db, root.as_deref()).await;
        }
    }
    followed.into_iter().map(|follow| follow.sentence).collect()
}

/// Apply the person's plan, then record the answer for a web app's
/// suggestion. That runs after the setup lock is released: the suggest
/// route takes the record lock before the setup lock.
#[cfg(test)]
pub(super) fn apply_and_settle(
    setup: &Setup,
    plan_id: &str,
    expected: Option<&PersonalRulePlan>,
    generated: &crate::skill_grow::ToolFileLines,
    merge: Option<PageRuleSnapshot>,
    render: &impl Fn(&str, &str) -> Result<SkillFiles>,
) -> Result<PersonalRuleVersion> {
    let answer = Answer {
        with_also: true,
        via: None,
    };
    apply_and_settle_answered(setup, plan_id, expected, generated, merge, answer, render)
}

/// [`apply_and_settle`], recording where the person answered.
fn apply_and_settle_answered(
    setup: &Setup,
    plan_id: &str,
    expected: Option<&PersonalRulePlan>,
    generated: &crate::skill_grow::ToolFileLines,
    merge: Option<PageRuleSnapshot>,
    answer: Answer,
    render: &impl Fn(&str, &str) -> Result<SkillFiles>,
) -> Result<PersonalRuleVersion> {
    let version = setup.apply_plan_answered(plan_id, expected, generated, merge, answer, render)?;
    super::web_suggestions::settle(setup, plan_id, WebSuggestionStatus::Accepted);
    Ok(version)
}

/// The person declined a plan that does not move page rules.
pub(super) fn decline_and_settle(setup: &Setup, plan_id: &str) -> Result<()> {
    // Read first and remove last: a decline that cannot be remembered must
    // leave the plan where it was, so the person can answer it again.
    let held = find_plan(setup, plan_id, false)?;
    if held.response.proposer.is_some() && held.pages.is_none() && held.restore.is_none() {
        setup.remember_declined_ai_plan(&held.response)?;
    }
    find_plan(setup, plan_id, true)?;
    super::web_suggestions::settle(setup, plan_id, WebSuggestionStatus::Declined);
    Ok(())
}

fn pages_setup() -> Result<Setup> {
    Ok(Setup::new(
        Setup::tool_home()?,
        wenlan_core::config::data_root().join("rulesync"),
    ))
}

pub(super) async fn preview_merge_pages(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Query(also): Query<AlsoQuery>,
) -> Result<Json<Option<PersonalRulePlan>>, ServerError> {
    require_local_reader(&headers)?;
    // An offer that cannot apply without its steps is not made to a client
    // that cannot show them.
    Ok(Json(
        merge_preview(&state)
            .await?
            .filter(|plan| also.with_also || !plan.needs_steps)
            .map(|plan| also.shown(plan)),
    ))
}

pub(super) async fn merge_preview(
    state: &SharedState,
) -> Result<Option<PersonalRulePlan>, ServerError> {
    let setup = pages_setup().map_err(server_error)?;
    let manifest = setup
        .load_if_present()
        .map_err(server_error)?
        .unwrap_or_else(empty_manifest);
    if !pages::merge_offered(&manifest) {
        return Ok(None);
    }
    let snapshot = merge_snapshot_within(state).await?;
    if !snapshot.has_candidates() {
        return Ok(None);
    }
    // Bound to the same lines the apply reads before the move.
    let generated = tool_lines_within(state, LIBRARY_WAIT).await?;
    tokio::task::spawn_blocking(move || {
        let _lock = setup.lock_quick()?;
        let page_plan = PagePlan::Merge(snapshot);
        let session = RenderSession::new(&setup.binary);
        let prepared = setup.prepare_page_plan(
            &manifest,
            &page_plan,
            &generated,
            Some(PAGES_PROPOSER.into()),
            &|tool, text| setup.render_member_rule(&session, tool, text),
        )?;
        Ok(Some(remember_plan(
            &setup,
            prepared,
            Vec::new(),
            None,
            Some(page_plan),
            false,
        )?))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(preview_error)
}

/// The card that only takes the older "How I work" heading out of shared
/// rules, for a person whose rules still carry it (UX-SKILL-31).
pub(super) async fn heading_drop_preview(
    state: &SharedState,
) -> Result<Option<PersonalRulePlan>, ServerError> {
    let setup = pages_setup().map_err(server_error)?;
    let Some(manifest) = setup.load_if_present().map_err(server_error)? else {
        return Ok(None);
    };
    if !pages::heading_drop_offered(&manifest) {
        return Ok(None);
    }
    let generated = tool_lines_within(state, LIBRARY_WAIT).await?;
    tokio::task::spawn_blocking(move || {
        let _lock = setup.lock_quick()?;
        let page_plan = PagePlan::heading_drop();
        let session = RenderSession::new(&setup.binary);
        let prepared = setup.prepare_page_plan(
            &manifest,
            &page_plan,
            &generated,
            Some(PAGES_PROPOSER.into()),
            &|tool, text| setup.render_member_rule(&session, tool, text),
        )?;
        Ok(Some(remember_plan(
            &setup,
            prepared,
            Vec::new(),
            None,
            Some(page_plan),
            false,
        )?))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(preview_error)
}

pub(super) async fn decline_merge_pages(
    State(state): State<SharedState>,
    headers: HeaderMap,
    Json(request): Json<PersonalRuleApplyRequest>,
) -> Result<Json<()>, ServerError> {
    require_local_person(&headers)?;
    let _serial = crate::skill_grow::SKILLS_MUTATION_LOCK.lock().await;
    let setup = pages_setup().map_err(server_error)?;
    let held = find_plan(&setup, &request.plan_id, false).map_err(server_error)?;
    if held.pages.as_ref().is_some_and(PagePlan::is_heading_drop) {
        return tokio::task::spawn_blocking(move || {
            pages_setup()?.keep_how_i_work_heading(&request.plan_id)
        })
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json)
        .map_err(server_error);
    }
    if !held.pages.as_ref().is_some_and(PagePlan::is_merge) {
        let plan_id = request.plan_id;
        tokio::task::spawn_blocking(move || decline_and_settle(&setup, &plan_id))
            .await
            .map_err(|error| ServerError::Internal(error.to_string()))?
            .map_err(server_error)?;
        return Ok(Json(()));
    }
    let snapshot = merge_snapshot_within(&state).await?;
    tokio::task::spawn_blocking(move || {
        let setup = pages_setup()?;
        setup.decline_page_plan(&request.plan_id, &snapshot)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

impl Setup {
    fn prepare_page_plan(
        &self,
        manifest: &Manifest,
        pages: &PagePlan,
        generated: &crate::skill_grow::ToolFileLines,
        proposer: Option<String>,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<Prepared> {
        self.prepare_page_plan_by(manifest, pages, generated, proposer, false, render)
    }

    fn prepare_page_plan_by(
        &self,
        manifest: &Manifest,
        pages: &PagePlan,
        generated: &crate::skill_grow::ToolFileLines,
        proposer: Option<String>,
        by_wenlan: bool,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<Prepared> {
        self.prepare_plan(
            manifest,
            PlanEdits {
                edits: &[],
                pages: Some(pages),
                restore: None,
                skip_also: false,
                by_wenlan,
            },
            generated,
            proposer,
            render,
        )
    }

    fn decline_page_plan(&self, id: &str, current: &PageRuleSnapshot) -> Result<()> {
        let _lock = self.lock()?;
        let held = find_plan(self, id, true)?;
        let Some(PagePlan::Merge(previous)) = held.pages else {
            // Any other plan: "Keep as is" just drops it. Nothing was written.
            return Ok(());
        };
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        settled(&manifest)?;
        ensure!(
            pages::merge_offered(&manifest) && fingerprint(&previous)? == fingerprint(current)?,
            "The page rules changed after the preview. Preview the move again."
        );
        // Declining changes only the offer. Existing tool-file edits need no
        // resolution for the person to keep their current delivery. A second
        // no, after Wenlan stopped writing the heading, is final.
        if manifest.page_rules == PageRulesState::Declined {
            manifest.how_i_work_heading_kept = true;
        }
        manifest.page_rules = PageRulesState::Declined;
        self.save(&manifest)
    }

    /// "Keep it" on the card that takes out the older heading: nothing in any
    /// file changes, and the card is not offered again.
    fn keep_how_i_work_heading(&self, id: &str) -> Result<()> {
        let _lock = self.lock()?;
        find_plan(self, id, true)?;
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        settled(&manifest)?;
        manifest.how_i_work_heading_kept = true;
        self.save(&manifest)
    }
}

pub(crate) fn pending_page_plans(setup: &Setup) -> Result<Vec<PersonalRulePlan>> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (plans, _) = load_plans(setup)?;
    Ok(plans.values().map(|plan| plan.response.clone()).collect())
}

/// After the move, a tool's save or removal of a rule used in every Space
/// becomes a personal-rule plan for shared rules. No page changes, so a page
/// never holds a rule the tools are not told while the person decides. Gives
/// the plan's id and what to say about an older one it replaced.
pub(crate) async fn propose_shared_line(
    headers: &HeaderMap,
    generated: crate::skill_grow::ToolFileLines,
    line: String,
    add: bool,
) -> Result<(String, String), ServerError> {
    require_local_reader(headers)?;
    let tool = proposer(headers)?;
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
        ensure!(
            manifest.page_rules == PageRulesState::Merged,
            "Page rules have not been moved."
        );
        let shared = &manifest.master.shared;
        let text = if add {
            pages::with_shared_line(shared, &line)
        } else {
            pages::without_shared_line(shared, &line)
        };
        ensure!(
            text != *shared,
            if add {
                "This is already a rule used in every Space; nothing was proposed."
            } else {
                "No rule used in every Space has these words; nothing was proposed."
            }
        );
        let edits = vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text,
            remove: false,
        }];
        let also = AlsoQuery { with_also: true };
        let id = build_plan(&setup, edits, None, &generated, tool, None, also)?.id;
        let replaced = if drop_older(&setup, &id)? {
            format!(" {REPLACED_OLDER}")
        } else {
            String::new()
        };
        Ok((id, replaced))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(|error| ServerError::Conflict(error.to_string()))
}

/// What a change to the page-backed shared lines did: the plan left waiting
/// for the person, if any, and the tools it left as they are because they
/// need review first (UX-SKILL-39), so whoever asked can say so.
#[derive(Debug, Default)]
pub(crate) struct PageRuleOutcome {
    pub plan_id: Option<String>,
    pub skipped_tools: Vec<SkippedTool>,
}

/// "Codex is not changed by this: it has something to review. Your other
/// tools get the change." for the skipped tools, or `None` when there are none.
pub(crate) fn skipped_tools_note(skipped: &[SkippedTool]) -> Option<String> {
    let names: Vec<&str> = skipped
        .iter()
        .map(|skipped| {
            personal_target(&skipped.tool)
                .map_or(skipped.tool.as_str(), |target| target.tool.display_name())
        })
        .collect();
    wenlan_core::rulesync_personal::skipped_tools_sentence(&names)
}

/// One skipped tool's reason and step, named once: a reason that opens with
/// the tool's rule file already names it.
pub(crate) fn skipped_tool_reason(skipped: &SkippedTool) -> String {
    let target = personal_target(&skipped.tool);
    let names_its_file = skipped
        .reason
        .split_whitespace()
        .next()
        .zip(target)
        .is_some_and(|(first, target)| {
            Path::new(first.trim_end_matches(':')) == Path::new(target.rules.destination)
        });
    if names_its_file {
        skipped.reason.clone()
    } else {
        let name = target.map_or(skipped.tool.as_str(), |target| target.tool.display_name());
        format!("{name}: {}", skipped.reason)
    }
}

/// The skip sentence followed by each tool's reason and step, as a saved or
/// removed rule's message ends (UX-SKILL-39).
pub(crate) fn skipped_tools_message(skipped: &[SkippedTool]) -> Option<String> {
    let note = skipped_tools_note(skipped)?;
    Some(
        std::iter::once(note)
            .chain(skipped.iter().map(skipped_tool_reason))
            .collect::<Vec<_>>()
            .join(" "),
    )
}

/// Called only by page actions that have already enforced their scope.
/// The exact local-person gate is the authority for an immediate apply.
pub(crate) async fn page_change(
    headers: &HeaderMap,
    generated: crate::skill_grow::ToolFileLines,
    snapshot: PageRuleSnapshot,
    remove: BTreeSet<String>,
    written: Option<&'static str>,
) -> Result<PageRuleOutcome, ServerError> {
    let proposer = Some(PAGES_PROPOSER.into());
    change_shared_lines(
        headers, generated, snapshot, remove, proposer, written, true,
    )
    .await
}

/// `error` from a step that runs after `written` already happened (a page
/// save, say): it keeps `written` in front, so it never reads as if nothing
/// changed.
pub(crate) fn after_write(error: ServerError, written: &str) -> ServerError {
    let reason = match error {
        ServerError::Conflict(reason) if reason == refusal::RULES_BUSY => {
            "Wenlan was busy and stopped waiting. Try again in a minute.".to_owned()
        }
        ServerError::Conflict(reason) if reason == refusal::RENDER_TOO_SLOW => {
            "preparing the tool files took too long. Try again in a minute.".to_owned()
        }
        ServerError::Conflict(reason) => reason,
        other => other.to_string(),
    };
    ServerError::Conflict(format!("{written}: {reason}"))
}

/// What a caller of [`page_change`] already wrote when it runs after a page
/// save: an error then says the page was saved and shared rules did not
/// change, never that nothing changed.
pub(crate) const PAGE_SAVED: &str = "The page was saved, but shared rules did not change";

/// After the move, a confirmed preference becomes one shared line. The
/// person's own confirm applies it at once; a tool's becomes a plan for the
/// person to confirm. `proposer` is the tool the preference came from.
pub(crate) async fn preference_change(
    headers: &HeaderMap,
    generated: crate::skill_grow::ToolFileLines,
    mut snapshot: PageRuleSnapshot,
    from_tool: Option<String>,
    own_words: bool,
) -> Result<PageRuleOutcome, ServerError> {
    // A saved tool name that could not be shown safely is not kept: the line
    // is still the person's, and an unsafe name would make every later
    // rules read fail.
    let proposer = match from_tool.filter(|tool| safe_tool_name(tool)) {
        Some(tool) => Some(tool),
        None => proposer(headers)?,
    };
    for rule in &mut snapshot.rules {
        rule.proposer.clone_from(&proposer);
    }
    change_shared_lines(
        headers,
        generated,
        snapshot,
        BTreeSet::new(),
        proposer,
        Some("The preference was confirmed, but shared rules did not change"),
        own_words,
    )
    .await
}

async fn change_shared_lines(
    headers: &HeaderMap,
    generated: crate::skill_grow::ToolFileLines,
    snapshot: PageRuleSnapshot,
    remove: BTreeSet<String>,
    proposer: Option<String>,
    written: Option<&'static str>,
    allow_confirm: bool,
) -> Result<PageRuleOutcome, ServerError> {
    require_local_reader(headers)?;
    let confirmed = require_local_person(headers).is_ok();
    let confirmed = confirmed && allow_confirm;
    if snapshot.rules.is_empty() && remove.is_empty() {
        return Ok(PageRuleOutcome::default());
    }
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let session = RenderSession::new(&setup.binary);
        let change = PageChange {
            snapshot,
            remove,
            confirmed,
            proposer,
        };
        setup.change_page_rules(&generated, change, &|tool, text| {
            setup.render_member_rule(&session, tool, text)
        })
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(|error| match written {
        Some(written) => server_error(error.context(written)),
        None => server_error(error),
    })
}

/// One change to the page-backed shared lines, and whether the local person
/// is the one asking for it.
pub(super) struct PageChange {
    pub snapshot: PageRuleSnapshot,
    pub remove: BTreeSet<String>,
    pub confirmed: bool,
    pub proposer: Option<String>,
}

impl Setup {
    fn change_page_rules(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        change: PageChange,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PageRuleOutcome> {
        self.change_page_rules_as(generated, change, applied::Extras::default(), render)
    }

    /// [`Self::change_page_rules`], when Wenlan applies the change itself
    /// or the person undoes one of Wenlan's (`extras`).
    fn change_page_rules_as(
        &self,
        generated: &crate::skill_grow::ToolFileLines,
        change: PageChange,
        extras: applied::Extras,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PageRuleOutcome> {
        let PageChange {
            snapshot,
            remove,
            confirmed,
            proposer,
        } = change;
        let by_wenlan = extras.auto.as_ref().is_some_and(|auto| auto.by_wenlan);
        let _lock = self.lock()?;
        let manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        if let Some(change) = &extras.undo_of_addition {
            applied::recheck_undo(&manifest, change, extras.auto.as_ref())?;
        }
        let pages = if extras.merge {
            PagePlan::Merge(snapshot)
        } else {
            PagePlan::Change { snapshot, remove }
        };
        let prepared =
            self.prepare_page_plan_by(&manifest, &pages, generated, proposer, by_wenlan, render)?;
        if prepared.plan.changes.is_empty() {
            // Nothing to write, but a record of what was decided still counts.
            if extras.merge {
                // The move itself is answered all the same, so it is done
                // and its offers go: a later pass finds nothing to redo.
                self.mark_merged_locked(extras.auto.and_then(|auto| auto.record))?;
            } else if let Some(auto) = extras.auto {
                self.record_auto(auto)?;
            }
            return Ok(PageRuleOutcome::default());
        }
        let plan = remember_plan(self, prepared, Vec::new(), None, Some(pages), confirmed)?;
        if let Some(auto) = extras.auto.clone() {
            applied::attach(self, &plan.id, auto)?;
        }
        if confirmed {
            let held = find_plan(self, &plan.id, false)?;
            // Applied at once, so nobody saw "Also does": its steps are left out.
            let answer = Answer::default();
            let result = self.commit_rule_plan(&held, generated, answer, render);
            self.settle_plan(&plan.id, false, result)?;
            // Applied at once: the tools it left as they are still need saying.
            Ok(PageRuleOutcome {
                plan_id: None,
                skipped_tools: held.response.skipped_after(true),
            })
        } else {
            Ok(PageRuleOutcome {
                plan_id: Some(plan.id),
                skipped_tools: plan.skipped_tools,
            })
        }
    }
}

pub(super) async fn history(
    headers: HeaderMap,
) -> Result<Json<Vec<PersonalRuleVersionSummary>>, ServerError> {
    require_local_reader(&headers)?;
    tokio::task::spawn_blocking(|| {
        let setup = Setup::system()?;
        let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
        manifest
            .personal_rule_history
            .iter()
            .map(|id| Ok(read_version(&setup, &manifest, id)?.summary))
            .collect::<Result<Vec<_>>>()
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

pub(super) async fn history_version(
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
) -> Result<Json<PersonalRuleVersion>, ServerError> {
    require_local_reader(&headers)?;
    tokio::task::spawn_blocking(move || {
        let setup = Setup::system()?;
        let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
        read_version(&setup, &manifest, &id)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

pub(super) async fn propose_restore(
    State(state): State<SharedState>,
    headers: HeaderMap,
    RoutePath(id): RoutePath<String>,
    Query(also): Query<AlsoQuery>,
) -> Result<Json<PersonalRulePlan>, ServerError> {
    require_local_reader(&headers)?;
    let tool = proposer(&headers)?;
    let generated = tool_lines_within(&state, LIBRARY_WAIT).await?;
    tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
        let version = read_version(&setup, &manifest, &id)?;
        let edits = restore_edits(&manifest, &version)?;
        build_plan(&setup, edits, None, &generated, tool, Some(version), also)
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map(Json)
    .map_err(server_error)
}

/// Undo the portable rules moved by the last first-time Bring in, as one
/// person action. The manifest binds this action to the exact current history
/// head, so later rule edits make the receipt stale instead of being erased.
pub(super) async fn undo_bring_in(
    State(state): State<SharedState>,
    headers: HeaderMap,
    RoutePath(previous_id): RoutePath<String>,
) -> Result<Json<PersonalRuleVersion>, ServerError> {
    require_local_person(&headers)?;
    let generated = tool_lines_within(&state, LIBRARY_WAIT).await?;
    let version = tokio::task::spawn_blocking(move || {
        let setup = pages_setup()?;
        let session = RenderSession::new(&setup.binary);
        perform_bring_in_undo(&setup, &previous_id, &generated, &|tool, text| {
            setup.render_member_rule(&session, tool, text)
        })
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))?
    .map_err(server_error)?;
    Ok(Json(version))
}

fn perform_bring_in_undo(
    setup: &Setup,
    previous_id: &str,
    generated: &crate::skill_grow::ToolFileLines,
    render: &impl Fn(&str, &str) -> Result<SkillFiles>,
) -> Result<PersonalRuleVersion> {
    let manifest = setup
        .load_if_present()?
        .context("The Bring in Undo is no longer available.")?;
    let receipt = manifest
        .bring_in_rule_undo
        .as_ref()
        .filter(|receipt| receipt.previous_version == previous_id)
        .context("The Bring in Undo is no longer available.")?;
    // The web app tells this refusal apart by its first sentence
    // (`isBringInUndoStale` in app/ui/lib/tauri.ts); keep them the same.
    ensure!(
        manifest.personal_rule_history.last() == Some(&receipt.current_version),
        "Rules changed since Bring in. This Undo was not applied."
    );
    let version = read_version(setup, &manifest, previous_id)?;
    let edits = restore_edits(&manifest, &version)?;
    let plan = build_plan_with_render(
        setup,
        edits,
        None,
        generated,
        None,
        Some(version),
        AlsoQuery { with_also: true },
        render,
    )?;
    let applied =
        setup.apply_plan_answered(&plan.id, None, generated, None, Answer::default(), render)?;
    let _lock = setup.lock()?;
    if let Some(mut manifest) = setup.load_if_present()? {
        if manifest
            .bring_in_rule_undo
            .as_ref()
            .is_some_and(|receipt| receipt.previous_version == previous_id)
        {
            manifest.bring_in_rule_undo = None;
            setup.save(&manifest)?;
        }
    }
    Ok(applied)
}

/// The plan is not held any more. Which of these happened is not kept.
const PLAN_GONE: &str =
    "This change is no longer waiting: it was already answered, replaced, out of date or expired. \
     If it is still needed, propose it again.";

fn fresh_plan_id(id: &str) -> Result<Uuid> {
    Uuid::parse_str(id).context(PLAN_GONE)
}

fn load_plans(setup: &Setup) -> Result<(BTreeMap<String, HeldPlan>, Snapshot)> {
    if !setup.data.try_exists()? {
        return Ok((BTreeMap::new(), Snapshot::Absent));
    }
    let root = setup.data_files()?.with_private_directories();
    let path = Path::new(PLANS_FILE);
    let mut seen = root.read_private(path, None)?;
    let mut plans: BTreeMap<String, HeldPlan> = match &seen {
        Snapshot::Absent => BTreeMap::new(),
        Snapshot::File { bytes, .. } => {
            serde_json::from_slice(bytes).context("Invalid personal rule plans")?
        }
        _ => bail!("Invalid personal rule plans file"),
    };
    let now = chrono::Utc::now().timestamp();
    let before = plans.len();
    plans.retain(|id, plan| {
        plan.home == setup.home
            && plan.data == setup.data
            && plan.response.id == *id
            && fresh_plan_id(id).is_ok_and(|parsed| parsed.simple().to_string() == *id)
            && plan.response.expires_at > now
    });
    if plans.len() != before {
        let next = Snapshot::file(serde_json::to_vec(&plans)?);
        ensure!(
            root.apply(path, &seen, &next, false)? == ApplyOutcome::Applied,
            "Personal rule plans changed while removing expired plans"
        );
        root.sync_directory(Path::new(""))?;
        seen = next;
    }
    Ok((plans, seen))
}

fn save_plans(setup: &Setup, plans: &BTreeMap<String, HeldPlan>, seen: &Snapshot) -> Result<()> {
    let root = setup.data_files()?.with_private_directories();
    let path = Path::new(PLANS_FILE);
    let next = Snapshot::file(serde_json::to_vec(plans)?);
    ensure!(
        root.apply(path, seen, &next, false)? == ApplyOutcome::Applied,
        "Personal rule plans changed while saving"
    );
    root.sync_directory(Path::new(""))?;
    Ok(())
}

fn remember_plan(
    setup: &Setup,
    mut prepared: Prepared,
    edits: Vec<PersonalRuleEdit>,
    restore: Option<PersonalRuleVersion>,
    pages: Option<PagePlan>,
    confirmed: bool,
) -> Result<PersonalRulePlan> {
    let id = Uuid::new_v4();
    prepared.plan.id = id.simple().to_string();
    if prepared.plan.expires_at != NEVER_EXPIRES {
        prepared.plan.expires_at = chrono::Utc::now().timestamp() + PLAN_LIFETIME.as_secs() as i64;
    }
    let response = prepared.plan;
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    // Wenlan's own offers (the page move, the heading removal) are made each
    // time the review list is read; the same offer keeps one plan.
    if let Some(held) = pages.as_ref().filter(|pages| is_offer(pages)) {
        let same = plans
            .iter()
            .find(|(_, plan)| same_signature(&plan.signature, &prepared.signature))
            .map(|(id, plan)| (id.clone(), plan.response.clone()));
        // Only the newest offer can still apply: an older one was made from
        // text that has since changed, so it must not linger.
        let before = plans.len();
        drop_offers_like(&mut plans, held, same.as_ref().map(|(id, _)| id.as_str()));
        if let Some((_, response)) = same {
            if plans.len() != before {
                save_plans(setup, &plans, &seen)?;
            }
            return Ok(response);
        }
    }
    // A restore and an edit with the same changes stay two plans.
    let same_restore = |held: &Option<PersonalRuleVersion>| {
        serde_json::to_value(held).ok() == serde_json::to_value(&restore).ok()
    };
    // A tool that asks again for the same change on the same rules (a retry
    // after its call gave up waiting) gets the plan it already has, not a
    // second one to review.
    if !confirmed && pages.is_none() {
        if let Some(plan) = plans.values().find(|plan| {
            plan.pages.is_none()
                && !refused_as_out_of_date(&plan.response.id)
                && same_signature(&plan.signature, &prepared.signature)
                && same_restore(&plan.restore)
        }) {
            return Ok(plan.response.clone());
        }
    }
    // Those a newer change replaces leave once it waits itself (`drop_older`).
    let replaced = if !confirmed && pages.is_none() && restore.is_none() {
        plans
            .values()
            .filter(|held| replaced_by(held, &response, &edits))
            .count()
    } else {
        0
    };
    // The person already confirmed this change: a queue full of AI
    // proposals must not stop their own edit.
    ensure!(
        confirmed || plans.len() - replaced < MAX_PLANS,
        "Too many personal rule plans are waiting. Review or decline one first."
    );
    plans.insert(
        id.simple().to_string(),
        HeldPlan {
            home: setup.home.clone(),
            data: setup.data.clone(),
            response: response.clone(),
            edits,
            signature: prepared.signature,
            restore,
            pages,
            auto: None,
        },
    );
    save_plans(setup, &plans, &seen)?;
    Ok(response)
}

pub(super) use wenlan_types::rulesync::REPLACED_OLDER;

/// Whether `held`, still waiting, is an older change from the same AI tool to
/// the same rules as this newer one.
fn replaced_by(held: &HeldPlan, newer: &PersonalRulePlan, edits: &[PersonalRuleEdit]) -> bool {
    let layers = |edits: &[PersonalRuleEdit]| {
        edits
            .iter()
            .map(|edit| edit.layer.clone())
            .collect::<BTreeSet<_>>()
    };
    newer.proposer.is_some()
        && held.pages.is_none()
        && held.restore.is_none()
        && held.response.expires_at != NEVER_EXPIRES
        && held.response.expires_at <= newer.expires_at
        && held.response.proposer == newer.proposer
        && layers(&held.edits) == layers(edits)
}

/// A newer change from the same AI tool to the same rules replaces its older
/// one once it waits too: a card never blocks the next one. One that went on
/// by itself replaces nothing, and an older one never replaces a newer. Says
/// whether any left.
pub(super) fn drop_older(setup: &Setup, id: &str) -> Result<bool> {
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    let Some(newer) = plans.get(id).cloned() else {
        return Ok(false);
    };
    if newer.pages.is_some() || newer.restore.is_some() {
        return Ok(false);
    }
    let before = plans.len();
    plans.retain(|key, held| key == id || !replaced_by(held, &newer.response, &newer.edits));
    let dropped = plans.len() != before;
    if dropped {
        save_plans(setup, &plans, &seen)?;
    }
    Ok(dropped)
}

/// The same change made again takes the place of one whose yes was refused,
/// also when the new one went on by itself.
fn drop_refused(setup: &Setup, newer: &PersonalRulePlan) -> Result<()> {
    let texts = |plan: &PersonalRulePlan| {
        plan.changes
            .iter()
            .map(|change| (change.layer.clone(), change.after.clone()))
            .collect::<Vec<_>>()
    };
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    let before = plans.len();
    plans.retain(|id, held| {
        *id == newer.id
            || !refused_as_out_of_date(id)
            || held.pages.is_some()
            || held.restore.is_some()
            || held.response.proposer != newer.proposer
            || texts(&held.response) != texts(newer)
    });
    if plans.len() != before {
        save_plans(setup, &plans, &seen)?;
    }
    Ok(())
}

/// Puts how an AI tool's change ended on its reply. Only one that waits
/// replaces the tool's older waiting change, and the reply says so.
fn settle_ai(
    setup: &Setup,
    plan: &mut PersonalRulePlan,
    outcome: &applied::AiPlanOutcome,
) -> Result<()> {
    let mut told = outcome.told();
    if let applied::AiPlanOutcome::Applied { id, .. } = outcome {
        plan.applied = true;
        plan.undo_code = Some(wenlan_types::undo::undo_code("rules", id, 0));
    } else if drop_older(setup, &plan.id)? {
        told = format!("{told} {REPLACED_OLDER}");
    }
    plan.told = Some(told);
    Ok(())
}

fn find_plan(setup: &Setup, id: &str, consume: bool) -> Result<HeldPlan> {
    let id = fresh_plan_id(id)?.simple().to_string();
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    let held = plans.get(&id).cloned().context(PLAN_GONE)?;
    if consume {
        plans.remove(&id);
        save_plans(setup, &plans, &seen)?;
    }
    Ok(held)
}

/// An applied plan leaves; when it was one of Wenlan's offers, every other
/// offer of its kind leaves too, as each was made from text that is gone.
fn consume_applied(setup: &Setup, id: &str) -> Result<()> {
    let id = fresh_plan_id(id)?.simple().to_string();
    let _guard = PLANS_LOCK.lock().unwrap_or_else(|error| error.into_inner());
    let (mut plans, seen) = load_plans(setup)?;
    let held = plans.remove(&id).context(PLAN_GONE)?;
    if let Some(pages) = held.pages.as_ref().filter(|pages| is_offer(pages)) {
        drop_offers_like(&mut plans, pages, None);
    }
    save_plans(setup, &plans, &seen)
}

/// Wenlan's own offers: the page move and the heading removal.
fn is_offer(pages: &PagePlan) -> bool {
    pages.is_merge() || pages.is_heading_drop()
}

/// Drop every held offer of the same kind as `pages`, except `keep`.
fn drop_offers_like(plans: &mut BTreeMap<String, HeldPlan>, pages: &PagePlan, keep: Option<&str>) {
    let merge = pages.is_merge();
    plans.retain(|id, plan| {
        Some(id.as_str()) == keep
            || !plan
                .pages
                .as_ref()
                .is_some_and(|held| is_offer(held) && held.is_merge() == merge)
    });
}

fn build_plan(
    setup: &Setup,
    edits: Vec<PersonalRuleEdit>,
    shared_read: Option<&str>,
    generated: &crate::skill_grow::ToolFileLines,
    proposer: Option<String>,
    restore: Option<PersonalRuleVersion>,
    also: AlsoQuery,
) -> Result<PersonalRulePlan> {
    let session = RenderSession::new(&setup.binary);
    let render = |tool: &str, text: &str| setup.render_member_rule(&session, tool, text);
    build_plan_with_render(
        setup,
        edits,
        shared_read,
        generated,
        proposer,
        restore,
        also,
        &render,
    )
}

/// Said to an AI tool whose edit went onto rules it had not all read.
const KEPT_NEWER: &str = "Other rules changed since you read them and stayed as they are. Call read_personal_rules before your next change.";

/// What became of an AI tool's edit of rules that changed since it read them.
#[derive(Default)]
struct Onto {
    /// Its text was older than today's.
    changed: bool,
    /// Its edit and the newer lines touch the same place.
    conflict: bool,
}

/// An AI tool sends the whole text back, so one that read the shared rules
/// before another change would take that change out unseen. Its edit goes onto
/// today's text instead. Where both touch the same lines its text stays as
/// sent: only the person may replace newer lines.
fn onto_todays_rules(today: &str, read: &str, edits: &mut Vec<PersonalRuleEdit>) -> Result<Onto> {
    let lines = |text: &str| {
        let text = text.replace("\r\n", "\n");
        match text.trim_end_matches('\n') {
            "" => String::new(),
            text => format!("{text}\n"),
        }
    };
    let (now, read) = (lines(today), lines(read));
    let Some(at) = edits
        .iter()
        .position(|edit| edit.layer == PersonalRuleLayer::Shared && now != read)
    else {
        return Ok(Onto::default());
    };
    let sent = lines(&edits[at].text);
    // A line that would land under another heading says something else.
    let placed = |merged: &String| {
        use wenlan_types::personal_rules::keeps_places;
        *merged == now || keeps_places(&now, merged) && keeps_places(&sent, merged)
    };
    let Some(mut merged) =
        wenlan_core::shared_space::merge::merge3_rules(&read, &now, &sent).filter(placed)
    else {
        return Ok(Onto {
            changed: true,
            conflict: true,
        });
    };
    let changed = merged != sent;
    if merged == now {
        // Nothing of it is left: any other layer in the same change goes on.
        ensure!(
            edits.len() > 1,
            wenlan_types::personal_rules::refusal::RULES_CHANGED_SINCE_READ
        );
        edits.remove(at);
        return Ok(Onto {
            changed,
            conflict: false,
        });
    }
    // Written the way today's text is.
    if !today.is_empty() && !today.ends_with('\n') {
        merged.truncate(merged.trim_end_matches('\n').len());
    }
    if today.contains("\r\n") {
        merged = merged.replace('\n', "\r\n");
    }
    edits[at].text = merged;
    Ok(Onto {
        changed,
        conflict: false,
    })
}

/// Whether the plan replaces a text that is not the one its AI tool read. One
/// tool's own rules and a read-when-needed rule are short, so the tool is sent
/// back to read instead of having its edit merged.
fn newer_than_read(plan: &PersonalRulePlan, reads: &[PersonalRuleEdit]) -> bool {
    let same = |one: &str, other: &str| {
        one.trim_end()
            .lines()
            .map(str::trim_end)
            .eq(other.trim_end().lines().map(str::trim_end))
    };
    plan.changes.iter().any(|change| {
        reads
            .iter()
            .any(|read| read.layer == change.layer && !same(&read.text, &change.before))
    })
}

#[allow(clippy::too_many_arguments)]
fn build_plan_with_render(
    setup: &Setup,
    mut edits: Vec<PersonalRuleEdit>,
    shared_read: Option<&str>,
    generated: &crate::skill_grow::ToolFileLines,
    proposer: Option<String>,
    restore: Option<PersonalRuleVersion>,
    also: AlsoQuery,
    render: &impl Fn(&str, &str) -> Result<SkillFiles>,
) -> Result<PersonalRulePlan> {
    let _lock = setup.lock_quick()?;
    let manifest = setup.load_if_present()?.unwrap_or_else(empty_manifest);
    let onto = match shared_read {
        Some(read) => onto_todays_rules(&manifest.master.shared, read, &mut edits)?,
        None => Onto::default(),
    };
    let prepare = |skip_also| {
        setup.prepare_plan(
            &manifest,
            PlanEdits {
                edits: &edits,
                pages: None,
                restore: restore.as_ref(),
                skip_also,
                by_wenlan: false,
            },
            generated,
            proposer.clone(),
            render,
        )
    };
    let mut prepared = prepare(false)?;
    prepared.plan.base_changed = onto.changed;
    prepared.plan.base_conflict = onto.conflict;
    // A client that does not show the steps is refused as it was before
    // them, and no card is left that it could never apply.
    if !also.with_also && prepared.plan.needs_steps {
        prepare(true)?;
    }
    remember_plan(setup, prepared, edits, restore, None, false).map(|plan| also.shown(plan))
}

/// History files are written before the manifest checkpoint. This intent is
/// persisted first so recovery can remove only this uncommitted version's
/// exact files if a crash or conflict interrupts the operation.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RuleHistoryJournal {
    files: BTreeMap<String, Vec<u8>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    archives: BTreeMap<String, Vec<u8>>,
}

fn history_path(id: &str) -> Result<PathBuf> {
    let parsed = Uuid::parse_str(id).context("Invalid rule version.")?;
    ensure!(parsed.simple().to_string() == id, "Invalid rule version.");
    Ok(Path::new(HISTORY_DIRECTORY).join(format!("v-{id}.json")))
}

fn archive_path(id: &str) -> Result<PathBuf> {
    let history = history_path(id)?;
    Ok(Path::new(HISTORY_DIRECTORY).join("archive").join(
        history
            .file_name()
            .context("Missing rule history file name")?,
    ))
}

impl RuleHistoryJournal {
    fn entries(&self) -> impl Iterator<Item = Result<(PathBuf, &Vec<u8>)>> {
        self.files
            .iter()
            .map(|(id, bytes)| Ok((history_path(id)?, bytes)))
            .chain(
                self.archives
                    .iter()
                    .map(|(id, bytes)| Ok((archive_path(id)?, bytes))),
            )
    }
}

fn write_history_files(setup: &Setup, journal: &RuleHistoryJournal) -> Result<()> {
    let root = setup.data_files()?.with_private_directories();
    let directory = Path::new(HISTORY_DIRECTORY);
    match root.read(directory, false)? {
        Snapshot::Absent => ensure!(
            root.apply(
                directory,
                &Snapshot::Absent,
                &Snapshot::private_directory(),
                false
            )? == ApplyOutcome::Applied,
            "Rule history changed while making its private folder."
        ),
        Snapshot::Directory { .. } => (),
        _ => bail!("The rule history folder is not a private directory."),
    }
    for entry in journal.entries() {
        let (path, bytes) = entry?;
        let desired = Snapshot::file(bytes.clone());
        match root.read_private(&path, None)? {
            Snapshot::Absent => ensure!(
                root.apply(&path, &Snapshot::Absent, &desired, false)? == ApplyOutcome::Applied,
                "Rule history changed while saving a version."
            ),
            current if current == desired => (),
            _ => bail!("A rule history version already exists with different contents."),
        }
    }
    if !journal.archives.is_empty() {
        root.sync_directory(&directory.join("archive"))?;
    }
    root.sync_directory(directory)?;
    root.sync_directory(Path::new(""))?;
    Ok(())
}

pub(super) fn has_team_rules_moved_history(setup: &Setup, manifest: &Manifest) -> Result<bool> {
    for id in &manifest.personal_rule_history {
        if read_version(setup, manifest, id)?.summary.cause == TEAM_RULES_MOVED_CAUSE {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(super) fn stage_team_rules_moved_history(setup: &Setup, manifest: &mut Manifest) -> Result<()> {
    settled(manifest)?;
    let mut versions = Vec::new();
    if manifest.personal_rule_history.is_empty() {
        versions.push(snapshot_baseline(
            manifest,
            &setup.home,
            Uuid::new_v4().simple().to_string(),
        )?);
    }
    versions.push(snapshot_version(
        manifest,
        &setup.home,
        PersonalRuleVersionSummary {
            id: Uuid::new_v4().simple().to_string(),
            time: Some(chrono::Utc::now().timestamp()),
            cause: TEAM_RULES_MOVED_CAUSE.into(),
            description: Some(TEAM_RULES_MOVED_SUMMARY.into()),
            author: None,
            proposer: None,
            confirmer: None,
            answered_via: None,
            plan_id: None,
            layers: Vec::new(),
        },
    )?);
    let journal = RuleHistoryJournal {
        files: versions
            .iter()
            .map(|version| Ok((version.summary.id.clone(), serde_json::to_vec(version)?)))
            .collect::<Result<_>>()?,
        archives: BTreeMap::new(),
    };
    manifest.personal_rule_journal = Some(journal.clone());
    setup.save(manifest)?;
    if let Err(error) = write_history_files(setup, &journal) {
        discard_history_journal(setup, manifest)?;
        return Err(error);
    }
    manifest
        .personal_rule_history
        .extend(versions.into_iter().map(|version| version.summary.id));
    manifest.personal_rule_journal = None;
    setup.save(manifest)?;
    Ok(())
}

pub(super) fn discard_history_journal(setup: &Setup, manifest: &mut Manifest) -> Result<()> {
    let Some(journal) = &manifest.personal_rule_journal else {
        return Ok(());
    };
    let root = setup.data_files()?.with_private_directories();
    for entry in journal.entries() {
        let (path, bytes) = entry?;
        let expected = Snapshot::file(bytes.clone());
        match root.read_private(&path, None)? {
            Snapshot::Absent => (),
            actual if actual == expected => ensure!(
                root.apply(&path, &actual, &Snapshot::Absent, false)? == ApplyOutcome::Applied,
                "Rule history changed while undoing an interrupted change."
            ),
            _ => bail!("A rule history version changed during recovery. It was left in place."),
        }
    }
    if !journal.archives.is_empty() {
        root.sync_directory(&Path::new(HISTORY_DIRECTORY).join("archive"))?;
    }
    root.sync_directory(Path::new(HISTORY_DIRECTORY))?;
    manifest.personal_rule_journal = None;
    setup.save(manifest)
}

pub(super) fn read_version(
    setup: &Setup,
    manifest: &Manifest,
    id: &str,
) -> Result<PersonalRuleVersion> {
    ensure!(
        manifest
            .personal_rule_history
            .iter()
            .any(|known| known == id),
        "Rule version not found."
    );
    let root = setup.data_files()?.with_private_directories();
    let Snapshot::File { bytes, .. } = root.read_private(&history_path(id)?, None)? else {
        bail!("The rule history version is missing.");
    };
    let version: PersonalRuleVersion =
        serde_json::from_slice(&bytes).context("Invalid rule history version")?;
    ensure!(
        version.summary.id == id,
        "The rule history version does not match its id."
    );
    validate_version(&version)?;
    Ok(version)
}

fn safe_origin_value(value: Option<&str>) -> bool {
    value.is_none_or(|value| {
        !value
            .chars()
            .any(|ch| ch.is_control() || wenlan_core::skill_registry::is_invisible(ch))
            && credential_line_numbers(value).is_empty()
    })
}

/// A page line is proposed by the pages themselves. A confirmed preference
/// has no page and keeps the tool it came from (`wenlan-cli`, `claude-code`).
fn proposer_fits(page: &wenlan_types::personal_rules::PersonalRulePageOrigin) -> bool {
    let preference = page.location.page_id.is_none() && page.rule_id.starts_with("preference:");
    page.proposer == PAGES_PROPOSER || (preference && safe_tool_name(&page.proposer))
}

fn safe_tool_name(name: &str) -> bool {
    !name.trim().is_empty() && safe_origin_value(Some(name))
}

fn safe_page_origins(origin: &PersonalRuleOrigin) -> bool {
    origin.pages.iter().all(|page| {
        origin.layer == PersonalRuleLayer::Shared
            && page.location.line != 0
            && safe_origin_value(page.location.page_id.as_deref())
            && safe_origin_value(Some(&page.rule_id))
            && safe_origin_value(page.author.as_deref())
            && proposer_fits(page)
            && matches!(
                page.confirmer.as_str(),
                "person" | wenlan_core::rule_auto::WENLAN
            )
    })
}

/// The most entries of what the person undid.
const MAX_UNDONE: usize = 20_000;

/// Personal metadata is persisted alongside the master. Reject invented or
/// unsafe journal contents before they can be displayed or used in recovery.
pub(super) fn validate_personal_metadata(manifest: &Manifest) -> Result<()> {
    let mut layers = BTreeSet::new();
    for record in &manifest.personal_rule_origins {
        ensure!(layers.insert(&record.layer), "Invalid saved rule origins.");
        ensure!(
            canonical_layer(record.layer.clone())? == record.layer,
            "Invalid saved rule origins."
        );
        ensure!(
            record.content_digest.len() == 64
                && record
                    .content_digest
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
            "Invalid saved rule origins."
        );
        for origin in record.lines.iter().flatten() {
            ensure!(
                origin.layer == record.layer
                    && safe_origin_value(origin.author.as_deref())
                    && safe_origin_value(origin.proposer.as_deref())
                    && safe_origin_value(origin.confirmer.as_deref())
                    && safe_page_origins(origin),
                "Invalid saved rule origins."
            );
        }
    }
    ensure!(
        manifest.auto_changes.len()
            <= wenlan_core::rule_auto::MOST_HELD_CHANGES + wenlan_core::rule_auto::KEEP_CHANGES
            && manifest
                .auto_changes
                .iter()
                .filter(|change| {
                    change.state != wenlan_core::rule_auto::AutoState::Applied
                        || (change.target != wenlan_core::rule_auto::AutoTarget::SpaceLines
                            && (change.op != wenlan_core::rule_auto::AutoOp::Remove
                                || matches!(
                                    change.target,
                                    wenlan_core::rule_auto::AutoTarget::AiRules { .. }
                                )))
                })
                .count()
                <= wenlan_core::rule_auto::KEEP_CHANGES
            && manifest.auto_undone.len() <= MAX_UNDONE,
        "Invalid saved rule changes."
    );
    let plain = |text: &str| text.len() <= 4_000 && !text.chars().any(char::is_control);
    // A rule's own words: a tab or a very long line is a rule like any other.
    // Refusing one already saved would leave all saved rules unreadable.
    let one_line = |text: &str| !text.contains('\n');
    let mut change_ids = BTreeSet::new();
    for change in &manifest.auto_changes {
        ensure!(
            change.id.len() == 32
                && change
                    .id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                && change_ids.insert(&change.id)
                && change.lines.len() <= applied::MOST_LINES_KEPT
                && change.skipped_tools.iter().all(|tool| plain(tool))
                && change.lines.iter().all(|line| {
                    one_line(&line.text)
                        && one_line(&line.source_text)
                        && line.memory_ids.iter().all(|id| plain(id))
                        && line.session_ids.iter().all(|id| plain(id))
                }),
            "Invalid saved rule changes."
        );
    }
    ensure!(
        manifest.auto_undone.iter().all(|entry| one_line(entry)),
        "Invalid saved rule changes."
    );
    let mut ids = BTreeSet::new();
    for id in &manifest.personal_rule_history {
        history_path(id)?;
        ensure!(ids.insert(id), "Invalid rule history index.");
    }
    if let Some(journal) = &manifest.personal_rule_journal {
        ensure!(
            !journal.files.is_empty() && journal.files.len() <= 2,
            "Invalid rule history journal."
        );
        for (id, bytes) in &journal.files {
            history_path(id)?;
            ensure!(!ids.contains(id), "Invalid rule history journal.");
            let version: PersonalRuleVersion =
                serde_json::from_slice(bytes).context("Invalid rule history journal")?;
            ensure!(version.summary.id == *id, "Invalid rule history journal.");
            validate_version(&version)?;
        }
        ensure!(journal.archives.len() <= 1, "Invalid rule archive journal.");
        for (id, bytes) in &journal.archives {
            archive_path(id)?;
            let version: PersonalRuleVersion = serde_json::from_slice(
                journal
                    .files
                    .get(id)
                    .context("Missing merge version for rule archive")?,
            )?;
            ensure!(
                version.summary.cause == MERGE_CAUSE,
                "Invalid rule archive journal."
            );
            let pages: BTreeMap<String, Vec<String>> =
                serde_json::from_slice(bytes).context("Invalid rule archive journal")?;
            ensure!(
                pages
                    .iter()
                    .all(|(page, lines)| safe_origin_value(Some(page))
                        && lines.iter().all(|line| !line.contains(['\n', '\r'])
                            && credential_line_numbers(line).is_empty())),
                "Invalid rule archive journal."
            );
        }
    }
    Ok(())
}

fn validate_version(version: &PersonalRuleVersion) -> Result<()> {
    ensure!(
        matches!(
            version.summary.cause.as_str(),
            "baseline"
                | "change"
                | "restore"
                | MERGE_CAUSE
                | PAGE_CHANGE_CAUSE
                | TEAM_RULES_MOVED_CAUSE
        ),
        "Invalid rule history version."
    );
    ensure!(
        safe_origin_value(version.summary.author.as_deref())
            && safe_origin_value(version.summary.proposer.as_deref())
            && safe_origin_value(version.summary.confirmer.as_deref()),
        "Invalid rule history origin."
    );
    let mut summary_layers = BTreeSet::new();
    for layer in &version.summary.layers {
        ensure!(
            summary_layers.insert(layer) && canonical_layer(layer.clone())? == *layer,
            "Invalid rule history layers."
        );
    }
    let mut layers = BTreeSet::new();
    for rule in &version.rules {
        ensure!(layers.insert(&rule.layer), "Invalid rule history version.");
        ensure!(
            canonical_layer(rule.layer.clone())? == rule.layer,
            "Invalid rule history layer."
        );
        personal_rule_content_digest(&rule.layer, &rule.text)?;
        ensure!(
            rule.origins.len() == rule.text.split_inclusive('\n').count(),
            "Invalid rule history origins."
        );
        for origin in rule.origins.iter().flatten() {
            ensure!(
                origin.layer == rule.layer
                    && safe_origin_value(origin.author.as_deref())
                    && safe_origin_value(origin.proposer.as_deref())
                    && safe_origin_value(origin.confirmer.as_deref())
                    && safe_page_origins(origin),
                "Invalid rule history origin."
            );
        }
        ensure!(
            rule.affected_tools
                .iter()
                .all(|tool| personal_target(tool).is_some()),
            "Invalid rule history tools."
        );
    }
    ensure!(
        layers.contains(&PersonalRuleLayer::Shared),
        "Invalid rule history version."
    );
    Ok(())
}

fn snapshot_version(
    manifest: &Manifest,
    home: &Path,
    summary: PersonalRuleVersionSummary,
) -> Result<PersonalRuleVersion> {
    let mut rules = vec![show_layer(manifest, home, &PersonalRuleLayer::Shared)?];
    for tool in manifest.master.overlays.keys() {
        rules.push(show_layer_text(
            manifest,
            home,
            &PersonalRuleLayer::Tool { tool: tool.clone() },
            true,
        )?);
    }
    for name in manifest.master.read_when_needed.keys() {
        rules.push(show_layer(
            manifest,
            home,
            &PersonalRuleLayer::ReadWhenNeeded { name: name.clone() },
        )?);
    }
    Ok(PersonalRuleVersion {
        summary,
        rules,
        team: Vec::new(),
    })
}

fn snapshot_baseline(manifest: &Manifest, home: &Path, id: String) -> Result<PersonalRuleVersion> {
    snapshot_version(
        manifest,
        home,
        PersonalRuleVersionSummary {
            id,
            cause: "baseline".into(),
            description: None,
            time: None,
            author: None,
            proposer: None,
            confirmer: None,
            answered_via: None,
            plan_id: None,
            layers: Vec::new(),
        },
    )
}

fn restore_edits(
    manifest: &Manifest,
    version: &PersonalRuleVersion,
) -> Result<Vec<PersonalRuleEdit>> {
    let mut wanted = BTreeMap::new();
    for rule in &version.rules {
        ensure!(
            wanted
                .insert(rule.layer.clone(), rule.text.clone())
                .is_none(),
            "Invalid rule history version."
        );
    }
    ensure!(
        wanted.contains_key(&PersonalRuleLayer::Shared),
        "Invalid rule history version."
    );
    for tool in manifest.master.overlays.keys() {
        wanted
            .entry(PersonalRuleLayer::Tool { tool: tool.clone() })
            .or_default();
    }
    // A tool that keeps its own version is left as it is; the restore applies
    // to the tools Wenlan writes.
    wanted.retain(|layer, _| {
        !matches!(layer, PersonalRuleLayer::Tool { tool }
            if manifest.master.kept_own_rule_files.contains(tool))
    });
    let removed: BTreeSet<_> = manifest
        .master
        .read_when_needed
        .keys()
        .filter(|name| {
            !wanted.contains_key(&PersonalRuleLayer::ReadWhenNeeded {
                name: (*name).clone(),
            })
        })
        .map(|name| PersonalRuleLayer::ReadWhenNeeded { name: name.clone() })
        .collect();
    Ok(wanted
        .into_iter()
        .map(|(layer, text)| PersonalRuleEdit {
            layer,
            text,
            remove: false,
        })
        .chain(removed.into_iter().map(|layer| PersonalRuleEdit {
            layer,
            text: String::new(),
            remove: true,
        }))
        .collect())
}

pub(super) struct RulePlanUpdate {
    master: PersonalMaster,
    origins: Vec<PersonalRuleLayerOrigins>,
    history: Vec<String>,
    authored: Option<BTreeMap<PathBuf, restore_rules::AuthoredRules>>,
    merge_pages: bool,
    kept_shared_duplicates: Option<BTreeMap<String, BTreeSet<String>>>,
    /// What Wenlan did by itself, recorded with the same checkpoint.
    auto: Option<applied::AutoUpdate>,
}

impl RulePlanUpdate {
    pub(super) fn commit(self, manifest: &mut Manifest) {
        let before = std::mem::replace(&mut manifest.master, self.master);
        rule_line_share::forget_gone_lines(manifest, &before.shared);
        manifest.personal_rule_origins = self.origins;
        manifest.personal_rule_history = self.history;
        manifest.personal_rule_journal = None;
        if self.merge_pages {
            manifest.page_rules = PageRulesState::Merged;
        }
        if let Some(authored) = self.authored {
            manifest.authored_rules = authored;
        }
        if let Some(kept) = self.kept_shared_duplicates {
            manifest.kept_shared_duplicates = kept;
        }
        if let Some(auto) = self.auto {
            auto.commit(manifest);
        }
    }
}

/// Give the existing source-following and tool-share writers the same private
/// history as explicit plans. The caller commits the returned update at its
/// own existing final checkpoint, or discards the journal on rollback.
pub(super) fn stage_master_history(
    setup: &Setup,
    manifest: &mut Manifest,
    next: PersonalMaster,
    person_confirmed: bool,
    allow_extension: bool,
) -> Result<Option<RulePlanUpdate>> {
    stage_master_history_with_origin(
        setup,
        manifest,
        next,
        person_confirmed.into(),
        allow_extension,
        false,
        false,
    )
}

/// The sync cleanup itself must keep Undo suppressions for other repeated
/// lines that the person restored in a tool's own rules.
pub(super) fn stage_master_cleanup_history(
    setup: &Setup,
    manifest: &mut Manifest,
    next: PersonalMaster,
) -> Result<Option<RulePlanUpdate>> {
    stage_master_history_with_origin(
        setup,
        manifest,
        next,
        MasterChangeOrigin::Source,
        false,
        true,
        false,
    )
}

#[derive(Clone, Copy)]
pub(super) enum MasterChangeOrigin<'a> {
    Person,
    AiTool,
    ToolEdit(&'a str),
    /// Brought in from the tools' own rules files: each line, trimmed, and
    /// the files that held it.
    BroughtIn(&'a BTreeMap<String, BTreeSet<String>>),
    Source,
}

impl From<bool> for MasterChangeOrigin<'_> {
    fn from(person_confirmed: bool) -> Self {
        if person_confirmed {
            Self::Person
        } else {
            Self::Source
        }
    }
}

fn target_name(tool: &str) -> &str {
    personal_target(tool).map_or(tool, |target| target.tool.display_name())
}

/// Name the files that held each line brought in at `at`. A line no file held
/// stays unknown, and a blank line says nothing.
fn name_rules_files(
    record: &mut PersonalRuleLayerOrigins,
    text: &str,
    files: &BTreeMap<String, BTreeSet<String>>,
    at: i64,
) {
    let own = match &record.layer {
        PersonalRuleLayer::Tool { tool } => Some(tool.clone()),
        _ => None,
    };
    for (slot, line) in record.lines.iter_mut().zip(text.split_inclusive('\n')) {
        let brought_in = slot
            .as_ref()
            .is_some_and(|origin| origin.time == Some(at) && origin.is_unknown());
        if !brought_in {
            continue;
        }
        let line = line.trim();
        if line.is_empty() {
            *slot = None;
        } else if let (Some(origin), Some(files)) = (slot.as_mut(), files.get(line)) {
            let names: Vec<_> = match &own {
                Some(tool) if files.contains(tool) => vec![target_name(tool)],
                _ => files.iter().map(|file| target_name(file)).collect(),
            };
            // A file name the saved record could not hold is left out: the
            // line stays unknown rather than the setup unreadable.
            let names: Vec<_> = names
                .into_iter()
                .filter(|name| {
                    safe_origin_value(Some(name)) && !name.contains(RULES_FILE_SEPARATOR)
                })
                .collect();
            if !names.is_empty() {
                let names = names.join(RULES_FILE_SEPARATOR);
                origin.proposer = Some(format!("{names}{RULES_FILE_SUFFIX}"));
            }
        }
    }
}

/// Record where the shared and tool rules in `manifest` came from when they
/// were just brought in: lines `before` already held keep their origin, and
/// new ones name the files that held them. `before` is none on a first Bring in.
pub(super) fn record_brought_in(
    manifest: &mut Manifest,
    before: Option<&Manifest>,
    files: &BTreeMap<String, BTreeSet<String>>,
) {
    let at = chrono::Utc::now().timestamp();
    let empty = empty_manifest();
    let before = before.unwrap_or(&empty);
    let layers = std::iter::once((PersonalRuleLayer::Shared, &manifest.master.shared)).chain(
        manifest
            .master
            .overlays
            .iter()
            .map(|(tool, text)| (PersonalRuleLayer::Tool { tool: tool.clone() }, text)),
    );
    let mut records = Vec::new();
    for (layer, after) in layers.filter(|(_, text)| !text.is_empty()) {
        let old_text = match &layer {
            PersonalRuleLayer::Tool { tool } => {
                before.master.overlays.get(tool).map_or("", String::as_str)
            }
            _ => before.master.shared.as_str(),
        };
        let old = before
            .personal_rule_origins
            .iter()
            .find(|record| record.layer == layer);
        let origin = PersonalRuleOrigin {
            author: None,
            proposer: None,
            confirmer: None,
            layer: layer.clone(),
            time: Some(at),
            pages: Vec::new(),
            kept_shared: false,
        };
        // Text the record refuses (UX-SKILL-28) stays unknown; it never stops
        // the Bring in.
        if let Ok(mut record) =
            confirmed_personal_rule_origins(&layer, old_text, after, old, &origin)
        {
            name_rules_files(&mut record, after, files, at);
            records.push(record);
        }
    }
    manifest
        .personal_rule_origins
        .retain(|old| !records.iter().any(|record| record.layer == old.layer));
    manifest.personal_rule_origins.extend(records);
}

fn stage_master_history_with_origin(
    setup: &Setup,
    manifest: &mut Manifest,
    next: PersonalMaster,
    origin: MasterChangeOrigin<'_>,
    allow_extension: bool,
    preserve_kept_duplicates: bool,
    force_baseline: bool,
) -> Result<Option<RulePlanUpdate>> {
    let mut layers = BTreeSet::from([PersonalRuleLayer::Shared]);
    layers.extend(
        manifest
            .master
            .overlays
            .keys()
            .chain(next.overlays.keys())
            .map(|tool| PersonalRuleLayer::Tool { tool: tool.clone() }),
    );
    layers.extend(
        manifest
            .master
            .read_when_needed
            .keys()
            .chain(next.read_when_needed.keys())
            .map(|name| PersonalRuleLayer::ReadWhenNeeded { name: name.clone() }),
    );
    let mut edits = Vec::new();
    for layer in layers {
        let (before, after) = match &layer {
            PersonalRuleLayer::Shared => (manifest.master.shared.clone(), next.shared.clone()),
            PersonalRuleLayer::Tool { tool } => (
                manifest
                    .master
                    .overlays
                    .get(tool)
                    .cloned()
                    .unwrap_or_default(),
                next.overlays.get(tool).cloned().unwrap_or_default(),
            ),
            PersonalRuleLayer::ReadWhenNeeded { name } => (
                manifest
                    .master
                    .read_when_needed
                    .get(name)
                    .map(ReadWhenNeeded::document)
                    .unwrap_or_default(),
                next.read_when_needed
                    .get(name)
                    .map(ReadWhenNeeded::document)
                    .unwrap_or_default(),
            ),
        };
        if before != after {
            let remove =
                matches!(layer, PersonalRuleLayer::ReadWhenNeeded { .. }) && after.is_empty();
            edits.push(PersonalRuleEdit {
                layer,
                text: after,
                remove,
            });
        }
    }
    if edits.is_empty() {
        return Ok(None);
    }
    // During adoption, the extension paths must remain recorded on disk until
    // the master and history checkpoint commits. Allow that one known journal
    // while still refusing every other outstanding write.
    if allow_extension {
        let extension = std::mem::take(&mut manifest.extension_paths);
        let check = settled(manifest);
        manifest.extension_paths = extension;
        check?;
    } else {
        settled(manifest)?;
    }
    let changes = preview_personal_rule_edits(&manifest.master, &edits)?;
    let at = chrono::Utc::now().timestamp();
    let confirmer = matches!(
        origin,
        MasterChangeOrigin::Person | MasterChangeOrigin::AiTool
    )
    .then(|| "person".to_owned());
    let proposer = match origin {
        MasterChangeOrigin::ToolEdit(tool) => {
            Some(format!("{}{HAND_EDIT_SUFFIX}", target_name(tool)))
        }
        _ => None,
    };
    let change_origin = origin;
    let mut origins = manifest.personal_rule_origins.clone();
    for change in &changes {
        let old = origins.iter().find(|record| record.layer == change.layer);
        let origin = PersonalRuleOrigin {
            author: confirmer.clone(),
            proposer: proposer.clone(),
            confirmer: confirmer.clone(),
            layer: change.layer.clone(),
            time: Some(at),
            pages: Vec::new(),
            kept_shared: false,
        };
        let mut record = confirmed_personal_rule_origins(
            &change.layer,
            &change.before,
            &change.after,
            old,
            &origin,
        )?;
        if let MasterChangeOrigin::BroughtIn(files) = change_origin {
            name_rules_files(&mut record, &change.after, files, at);
        }
        origins.retain(|old| old.layer != change.layer);
        origins.push(record);
    }
    let mut history = manifest.personal_rule_history.clone();
    let mut versions = Vec::new();
    if history.is_empty() || force_baseline {
        let id = Uuid::new_v4().simple().to_string();
        versions.push(snapshot_baseline(manifest, &setup.home, id.clone())?);
        history.push(id);
    }
    let id = Uuid::new_v4().simple().to_string();
    let old_master = std::mem::replace(&mut manifest.master, next.clone());
    let old_origins = std::mem::replace(&mut manifest.personal_rule_origins, origins.clone());
    let version = snapshot_version(
        manifest,
        &setup.home,
        PersonalRuleVersionSummary {
            id: id.clone(),
            cause: "change".into(),
            description: None,
            time: Some(at),
            author: confirmer.clone(),
            proposer,
            confirmer,
            answered_via: matches!(origin, MasterChangeOrigin::AiTool)
                .then_some(AnsweredVia::AiTool),
            plan_id: None,
            layers: changes.iter().map(|change| change.layer.clone()).collect(),
        },
    );
    manifest.master = old_master;
    manifest.personal_rule_origins = old_origins;
    versions.push(version?);
    history.push(id);
    let files = versions
        .iter()
        .map(|version| Ok((version.summary.id.clone(), serde_json::to_vec(version)?)))
        .collect::<Result<BTreeMap<_, _>>>()?;
    let journal = RuleHistoryJournal {
        files,
        archives: BTreeMap::new(),
    };
    manifest.personal_rule_journal = Some(journal.clone());
    setup.save(manifest)?;
    if let Err(error) = write_history_files(setup, &journal) {
        discard_history_journal(setup, manifest)?;
        return Err(error);
    }
    let mut kept_shared_duplicates = manifest.kept_shared_duplicates.clone();
    if !preserve_kept_duplicates {
        for change in &changes {
            match &change.layer {
                PersonalRuleLayer::Shared => {}
                PersonalRuleLayer::Tool { tool } => {
                    if let (Some(kept), Some(text)) = (
                        kept_shared_duplicates.get_mut(tool),
                        next.overlays.get(tool),
                    ) {
                        crate::rulesync_layers::retain_kept_shared_duplicate_keys(kept, text);
                    } else if !next.overlays.contains_key(tool) {
                        kept_shared_duplicates.remove(tool);
                    }
                }
                PersonalRuleLayer::ReadWhenNeeded { .. } => {}
            }
        }
    }
    Ok(Some(RulePlanUpdate {
        master: next,
        origins,
        history,
        authored: None,
        merge_pages: false,
        kept_shared_duplicates: Some(kept_shared_duplicates),
        auto: None,
    }))
}

fn save_rule_checkpoint(setup: &Setup, manifest: &Manifest) -> Result<()> {
    #[cfg(test)]
    share_rules::before_rule_final_checkpoint()?;
    setup.save(manifest)?;
    #[cfg(test)]
    share_rules::after_rule_final_checkpoint()?;
    Ok(())
}

fn recover_unconfirmed_checkpoint(setup: &Setup) -> Result<()> {
    let mut durable = setup
        .load()
        .context("Could not check the rule change after a write failure. Check rule history before retrying")?
        .context("The rule state is missing after a write failure. Check rule history before retrying")?;
    ensure!(
        durable.rule_share.is_some() || durable.personal_rule_journal.is_some(),
        "The final rule checkpoint could not be confirmed. The change may have been applied; check rule history before retrying."
    );
    let root = setup.home_files()?;
    setup.recover_pending(&root, &mut durable)
}

pub(super) fn checkpoint_master_change(
    setup: &Setup,
    manifest: &mut Manifest,
    before: Manifest,
    person_confirmed: bool,
) -> Result<()> {
    checkpoint_master_change_with_origin(setup, manifest, before, person_confirmed.into())
}

pub(super) fn checkpoint_master_change_with_origin(
    setup: &Setup,
    manifest: &mut Manifest,
    before: Manifest,
    origin: MasterChangeOrigin<'_>,
) -> Result<()> {
    checkpoint_master_change_inner(setup, manifest, before, origin, false)
}

pub(super) fn checkpoint_bring_in_share(
    setup: &Setup,
    manifest: &mut Manifest,
    before: Manifest,
    files: &BTreeMap<String, BTreeSet<String>>,
) -> Result<()> {
    let origin = MasterChangeOrigin::BroughtIn(files);
    checkpoint_master_change_inner(setup, manifest, before, origin, true)
}

fn checkpoint_master_change_inner(
    setup: &Setup,
    manifest: &mut Manifest,
    before: Manifest,
    origin: MasterChangeOrigin<'_>,
    force_baseline: bool,
) -> Result<()> {
    let mut next = std::mem::replace(manifest, before);
    let allow_extension = !manifest.extension_paths.is_empty();
    if let Some(update) = stage_master_history_with_origin(
        setup,
        manifest,
        next.master.clone(),
        origin,
        allow_extension,
        false,
        force_baseline,
    )? {
        update.commit(&mut next);
    }
    restore_rules::forget_replaced_shared(&mut next, &manifest.master);
    rule_line_share::forget_gone_lines(&mut next, &manifest.master.shared);
    *manifest = next;
    if let Err(error) = save_rule_checkpoint(setup, manifest) {
        recover_unconfirmed_checkpoint(setup)?;
        return Err(error.context("The rule change was not applied"));
    }
    Ok(())
}

fn next_origins(
    manifest: &Manifest,
    held: &HeldPlan,
    at: i64,
    page_origins: Option<Vec<Option<PersonalRuleOrigin>>>,
) -> Result<Vec<PersonalRuleLayerOrigins>> {
    let mut records = manifest.personal_rule_origins.clone();
    if let Some(mut lines) = page_origins {
        let change = &held.response.changes[0];
        for origin in lines.iter_mut().flatten() {
            if origin.time.is_none() && !origin.kept_shared && !origin.pages.is_empty() {
                origin.time = Some(at);
                if held.pages.as_ref().is_some_and(|pages| !pages.is_merge()) && held.auto.is_none()
                {
                    // Not Wenlan's change, and not an Undo either: lines an
                    // Undo puts back are confirmed by the person, not
                    // written by them.
                    origin.author = Some("person".into());
                }
            }
        }
        records.retain(|record| record.layer != PersonalRuleLayer::Shared);
        records.push(PersonalRuleLayerOrigins {
            layer: PersonalRuleLayer::Shared,
            content_digest: personal_rule_content_digest(
                &PersonalRuleLayer::Shared,
                &change.after,
            )?,
            lines,
        });
        return Ok(records);
    }
    // A line Wenlan applied by itself (UX-SKILL-54) is Wenlan's, never the
    // person's: the person did not write or confirm it.
    let by_wenlan = held.auto.as_ref().is_some_and(|auto| auto.by_wenlan);
    for change in &held.response.changes {
        let old = records.iter().find(|record| record.layer == change.layer);
        let confirmed = PersonalRuleOrigin {
            author: (!by_wenlan).then(|| "person".into()),
            proposer: held.response.proposer.clone(),
            confirmer: Some(
                if by_wenlan {
                    wenlan_core::rule_auto::WENLAN
                } else {
                    wenlan_core::rule_auto::PERSON
                }
                .into(),
            ),
            layer: change.layer.clone(),
            time: Some(at),
            pages: Vec::new(),
            kept_shared: false,
        };
        let restored = held.restore.as_ref().and_then(|version| {
            version.rules.iter().find(|rule| {
                rule.layer == change.layer
                    && rule.text == change.after
                    && rule.origins.len() == rule.text.split_inclusive('\n').count()
                    && rule
                        .origins
                        .iter()
                        .flatten()
                        .all(|origin| origin.layer == rule.layer)
            })
        });
        let record = if let Some(restored) = restored {
            PersonalRuleLayerOrigins {
                layer: change.layer.clone(),
                content_digest: personal_rule_content_digest(&change.layer, &change.after)?,
                lines: restored.origins.clone(),
            }
        } else {
            let mut record = confirmed_personal_rule_origins(
                &change.layer,
                &change.before,
                &change.after,
                old,
                &confirmed,
            )?;
            if held.auto.as_ref().is_some_and(|auto| auto.from_library) {
                // The other computer knows who wrote them; here nobody does.
                for line in &mut record.lines {
                    line.take_if(|origin| *origin == confirmed);
                }
            }
            record
        };
        records.retain(|old| old.layer != change.layer);
        // A removed item has no lines left to account for.
        let removed = matches!(change.layer, PersonalRuleLayer::ReadWhenNeeded { .. })
            && change.after.is_empty();
        if !removed {
            records.push(record);
        }
    }
    Ok(records)
}

impl Setup {
    #[cfg(test)]
    fn apply_rule_plan(
        &self,
        id: &str,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PersonalRuleVersion> {
        self.apply_plan(id, None, generated, None, render)
    }

    #[cfg(test)]
    fn apply_plan(
        &self,
        id: &str,
        expected: Option<&PersonalRulePlan>,
        generated: &crate::skill_grow::ToolFileLines,
        current_merge: Option<PageRuleSnapshot>,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PersonalRuleVersion> {
        // "Apply", with the steps the plan lists.
        let answer = Answer {
            with_also: true,
            via: None,
        };
        self.apply_plan_answered(id, expected, generated, current_merge, answer, render)
    }

    /// Apply a waiting plan, recording where the person answered.
    fn apply_plan_answered(
        &self,
        id: &str,
        expected: Option<&PersonalRulePlan>,
        generated: &crate::skill_grow::ToolFileLines,
        current_merge: Option<PageRuleSnapshot>,
        answer: Answer,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PersonalRuleVersion> {
        let _lock = self.lock()?;
        // A plan leaves only once it is applied: a refusal keeps the card.
        let mut held = find_plan(self, id, false)?;
        // Bind the yes to the plan the person was shown, not to whatever the
        // plan file holds under that id now.
        ensure!(
            expected.is_none_or(|expected| *expected == held.response
                || !answer.with_also && *expected == held.response.without_steps()),
            "The change waiting is not the one you reviewed. Review it again."
        );
        if held.pages.as_ref().is_some_and(PagePlan::is_merge) {
            held.pages = Some(PagePlan::Merge(
                current_merge.context("Preview the page rules again.")?,
            ));
        }
        let person_change = held.pages.is_none() && held.restore.is_none() && held.auto.is_none();
        // Looked at first, so an altered item never stays on the list.
        if person_change
            && held.response.changes.iter().any(|change| {
                let label = match &change.layer {
                    PersonalRuleLayer::Shared => "shared rules".to_owned(),
                    PersonalRuleLayer::Tool { tool } => format!("{tool} rules"),
                    PersonalRuleLayer::ReadWhenNeeded { name } => {
                        format!("read-when-needed rule {name}")
                    }
                };
                let (_, _, diff) = wenlan_core::rulesync_personal::describe_change(
                    &label,
                    &change.before,
                    &change.after,
                );
                let edited = held.edits.iter().any(|edit| {
                    edit.layer == change.layer
                        && match &edit.layer {
                            PersonalRuleLayer::ReadWhenNeeded { .. } if !edit.remove => {
                                wenlan_core::rulesync_personal::ReadWhenNeeded::parse_document(
                                    &edit.text,
                                )
                                .is_ok_and(|item| item.document() == change.after)
                            }
                            _ => edit.text == change.after,
                        }
                });
                !edited
                    || wenlan_core::skill_registry::printable(&diff).replace('\t', "<U+0009>")
                        != change.diff
            })
        {
            return self.settle_plan(id, true, Err(InvalidPlan.into()));
        }
        // Another change approved since this one was shown does not void it.
        let mut held = self.carried_over(held, generated, render)?;
        if held.auto.is_none() {
            let settings = wenlan_core::shared_space::settings_path();
            let hosts_a_team = wenlan_core::rulesync_team::hosts_a_team(&settings);
            held.auto = applied::approved_change(&held, &answer, hosts_a_team);
        }
        let result = self.commit_rule_plan(&held, generated, answer, render);
        if person_change
            && result
                .as_ref()
                .is_err_and(|error| error.downcast_ref::<PlanOutOfDate>().is_some())
        {
            tracing::warn!(plan_id = %id, "waiting rule change is out of date");
            if let Ok(mut refused) = REFUSED_AS_OUT_OF_DATE.lock() {
                refused.insert(held.response.id.clone());
            }
            return Err(anyhow::anyhow!(refusal::WAITING_PLAN_OUT_OF_DATE));
        }
        self.settle_plan(id, true, result)
    }

    /// How other plans end: they leave once applied, or with a refusal that
    /// means it can never apply as shown (`PlanOutOfDate`). A waiting card
    /// held back by a tool or a write stays for another try; a plan that was
    /// never a waiting card (a change the person already confirmed) leaves on
    /// any failure.
    fn settle_plan<T>(&self, id: &str, waiting: bool, result: Result<T>) -> Result<T> {
        match result {
            Ok(value) => {
                consume_applied(self, id)?;
                Ok(value)
            }
            Err(error) => {
                if !waiting
                    || error.downcast_ref::<PlanOutOfDate>().is_some()
                    || error.is::<InvalidPlan>()
                {
                    find_plan(self, id, true)?;
                }
                Err(error)
            }
        }
    }

    fn commit_rule_plan(
        &self,
        held: &HeldPlan,
        generated: &crate::skill_grow::ToolFileLines,
        answer: Answer,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<PersonalRuleVersion> {
        let answered_via = answer.via;
        let root = self.home_files()?;
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        settled(&manifest)?;
        if let Some(version) = &held.restore {
            let current = read_version(self, &manifest, &version.summary.id)?;
            ensure!(
                serde_json::to_vec(&current)? == serde_json::to_vec(version)?,
                "The history version changed after the preview. Propose the restore again."
            );
        }
        let prepare = |skip_also| {
            self.prepare_plan(
                &manifest,
                PlanEdits {
                    edits: &held.edits,
                    pages: held.pages.as_ref(),
                    restore: held.restore.as_ref(),
                    skip_also,
                    by_wenlan: held.auto.as_ref().is_some_and(|auto| auto.by_wenlan),
                },
                generated,
                held.response.proposer.clone(),
                render,
            )
        };
        let prepared = prepare(false).map_err(|error| {
            // A tool this plan reaches started needing review since it was shown.
            if error.is::<NeedsReviewFirst>() {
                PlanOutOfDate(
                    "The rules or tool files changed after the preview. Propose the change again.",
                )
                .into()
            } else {
                error
            }
        })?;
        // Checked first: answering a tool's card also changes the rules. A
        // tool that left the skipped set was reviewed; one that joined it
        // had its file changed, which the generic refusal covers.
        let skipped_ids = |skipped: &[SkippedTool]| {
            skipped
                .iter()
                .map(|skipped| skipped.tool.clone())
                .collect::<BTreeSet<_>>()
        };
        let now_skipped = skipped_ids(&prepared.plan.skipped_tools);
        let shown_skipped = skipped_ids(&held.response.skipped_tools);
        let signed_the_same = same_signature(&prepared.signature, &held.signature);
        // The signature covers all of these, so a difference under the same
        // one means the saved item itself was altered.
        let saved_item_differs = prepared.plan.changes != held.response.changes
            || prepared.plan.proposer != held.response.proposer
            || prepared.plan.page_merge != held.response.page_merge
            || prepared.plan.blocked_tools != held.response.blocked_tools
            || prepared.plan.unmanaged_tools != held.response.unmanaged_tools
            || now_skipped != shown_skipped;
        if saved_item_differs && signed_the_same {
            return Err(InvalidPlan.into());
        }
        // A plan shown before steps existed listed such a tool as skipped;
        // nobody reviewed it, so that reason is not given for it.
        let reviewed = |tool: &&String| {
            !prepared
                .plan
                .also_does
                .iter()
                .any(|step| step.tool == **tool)
        };
        if shown_skipped
            .difference(&now_skipped)
            .any(|tool| reviewed(&tool))
        {
            return Err(PlanOutOfDate(SKIPPED_CHANGED_AFTER_PREVIEW).into());
        }
        if now_skipped.difference(&shown_skipped).next().is_some() {
            return Err(PlanOutOfDate(
                "The rules or tool files changed after the preview. Propose the change again.",
            )
            .into());
        }
        // A change an earlier version prepared is checked below against what
        // the person saw, so an update alone never loses it.
        let from_before_an_update = held.pages.is_none()
            && held.restore.is_none()
            && !held.signature.starts_with(SIGNED_BY);
        if !signed_the_same && !from_before_an_update {
            return Err(PlanOutOfDate(
                "The rules or tool files changed after the preview. Propose the change again.",
            )
            .into());
        }
        // The signature leaves out the steps for a removed tool file.
        if saved_item_differs || prepared.plan.also_does != held.response.also_does {
            return Err(PlanOutOfDate(
                "The rules or tool files changed after the preview. Propose the change again.",
            )
            .into());
        }
        // "Apply without these" is the plan as it was before its steps
        // existed, checked against the plan the person saw first. A change
        // only those tools would get is refused as it was then.
        let prepared = if !answer.with_also && !prepared.plan.also_does.is_empty() {
            let without = prepare(true)?;
            // The tools left out are the ones the plan said it would leave.
            if skipped_ids(&without.plan.skipped_tools)
                != skipped_ids(&held.response.without_steps().skipped_tools)
            {
                return Err(PlanOutOfDate(
                    "The rules or tool files changed after the preview. Propose the change again.",
                )
                .into());
            }
            without
        } else {
            prepared
        };
        ensure!(
            prepared.plan.blocked_tools.is_empty(),
            "A tool needs review before these rules can be changed. {} Propose the change again after resolving it.",
            prepared.plan.blocked_tools.join(" ")
        );
        let at = chrono::Utc::now().timestamp();
        let origins = next_origins(&manifest, held, at, prepared.page_origins)?;
        let mut history = manifest.personal_rule_history.clone();
        let mut versions = Vec::new();
        if history.is_empty() {
            let id = Uuid::new_v4().simple().to_string();
            let baseline = snapshot_baseline(&manifest, &self.home, id.clone())?;
            history.push(id);
            versions.push(baseline);
        }
        let next_id = Uuid::new_v4().simple().to_string();
        let old_master = std::mem::replace(&mut manifest.master, prepared.next_master.clone());
        let old_origins = std::mem::replace(&mut manifest.personal_rule_origins, origins.clone());
        let version = snapshot_version(
            &manifest,
            &self.home,
            PersonalRuleVersionSummary {
                id: next_id.clone(),
                description: None,
                cause: if held.pages.as_ref().is_some_and(PagePlan::is_merge) {
                    MERGE_CAUSE
                } else if held.pages.is_some() {
                    PAGE_CHANGE_CAUSE
                } else if held.restore.is_some() {
                    "restore"
                } else {
                    "change"
                }
                .into(),
                time: Some(at),
                author: (!held.pages.as_ref().is_some_and(PagePlan::is_merge)
                    && !held
                        .auto
                        .as_ref()
                        .is_some_and(|auto| auto.by_wenlan || auto.undo.is_some()))
                .then(|| "person".into()),
                proposer: held.response.proposer.clone(),
                confirmer: Some(
                    if held.auto.as_ref().is_some_and(|auto| auto.by_wenlan) {
                        wenlan_core::rule_auto::WENLAN
                    } else {
                        wenlan_core::rule_auto::PERSON
                    }
                    .into(),
                ),
                answered_via,
                plan_id: Some(held.response.id.clone()),
                layers: held
                    .response
                    .changes
                    .iter()
                    .map(|change| change.layer.clone())
                    .collect(),
            },
        );
        manifest.master = old_master;
        manifest.personal_rule_origins = old_origins;
        let version = version?;
        history.push(next_id.clone());
        versions.push(version.clone());
        let files = versions
            .iter()
            .map(|version| Ok((version.summary.id.clone(), serde_json::to_vec(version)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        let archives = match held.pages.as_ref().and_then(PagePlan::archive) {
            Some(archive) => BTreeMap::from([(next_id, serde_json::to_vec(&archive)?)]),
            None => BTreeMap::new(),
        };
        let journal = RuleHistoryJournal { files, archives };
        manifest.personal_rule_journal = Some(journal.clone());
        self.save(&manifest)?;
        if let Err(error) = write_history_files(self, &journal) {
            discard_history_journal(self, &mut manifest)?;
            return Err(error);
        }
        let mut kept_shared_duplicates = manifest.kept_shared_duplicates.clone();
        if held.restore.is_some() {
            kept_shared_duplicates = prepared
                .next_master
                .overlays
                .iter()
                .filter_map(|(tool, text)| {
                    let repeated = crate::rulesync_layers::repeated_shared_rule_keys(
                        text,
                        &prepared.next_master.shared,
                        &super::repeat_owner(&manifest, tool),
                    );
                    (!repeated.is_empty()).then_some((tool.clone(), repeated))
                })
                .collect();
        } else {
            for rule in &held.response.changes {
                match &rule.layer {
                    PersonalRuleLayer::Tool { tool } => {
                        if let (Some(kept), Some(text)) = (
                            kept_shared_duplicates.get_mut(tool),
                            prepared.next_master.overlays.get(tool),
                        ) {
                            crate::rulesync_layers::retain_kept_shared_duplicate_keys(kept, text);
                        } else if !prepared.next_master.overlays.contains_key(tool) {
                            kept_shared_duplicates.remove(tool);
                        }
                    }
                    PersonalRuleLayer::Shared => {}
                    PersonalRuleLayer::ReadWhenNeeded { .. } => {}
                }
            }
        }
        let update = RulePlanUpdate {
            master: prepared.next_master,
            origins,
            history,
            authored: Some(prepared.next_authored),
            merge_pages: held.pages.as_ref().is_some_and(PagePlan::is_merge),
            kept_shared_duplicates: Some(kept_shared_duplicates),
            auto: held.auto.clone(),
        };
        if prepared.operations.is_empty() {
            update.commit(&mut manifest);
            if let Err(error) = save_rule_checkpoint(self, &manifest) {
                recover_unconfirmed_checkpoint(self)?;
                return Err(error.context("The rule change was not applied"));
            }
            return Ok(version);
        }
        let expected = prepared.operations.len();
        let result = self.apply_batch(
            &root,
            &mut manifest,
            prepared.operations,
            BatchMode::PersonalRules(update),
        );
        let succeeded = result.as_ref().is_ok_and(|outcomes| {
            outcomes.len() == expected
                && outcomes
                    .iter()
                    .all(|(_, outcome)| *outcome == ApplyOutcome::Applied)
        });
        if !succeeded {
            if result.is_err() {
                // The final checkpoint can fail after the in-memory journal
                // was cleared. Only the durable manifest can say whether the
                // batch is still recoverable or the change may have landed.
                recover_unconfirmed_checkpoint(self)?;
            } else {
                self.recover_pending(&root, &mut manifest)?;
                discard_history_journal(self, &mut manifest)?;
            }
            return match result {
                Ok(_) => Err(anyhow::anyhow!(
                    "A tool file changed. Propose the change again."
                )),
                Err(error) => Err(error.context("The rule change was not applied")),
            };
        }
        Ok(version)
    }
}
