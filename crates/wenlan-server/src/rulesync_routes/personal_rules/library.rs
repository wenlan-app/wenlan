// SPDX-License-Identifier: Apache-2.0
//! The person's rules and skills on their other computers, through the library's folder
//! (`wenlan_core::shared_space::{rules, skills}`).
//!
//! What another computer changed is written here the way every other change
//! to the rules is: into Wenlan's copy, a history version, and each tool's
//! file. It asks nothing, because the person made the change already. A tool
//! whose file waits for a review is left out, as when the person changes a
//! rule here. The lines keep no record of who wrote them, so Wenlan never
//! takes one out by itself.
//!
//! A skill can run something, so it comes in the way an AI tool's save does:
//! a plain one goes to the tools with Undo, any other waits for the person.

use std::sync::Mutex;
use std::time::Instant;

use wenlan_core::shared_space::rules::{self as shared, Part, Texts};
use wenlan_core::shared_space::skills as shared_skills;
use wenlan_types::shared_space::{NotSynced, NotSyncedKind, NotSyncedWhy};

use super::applied::AutoUpdate;
use super::*;

/// A change that could not be written is tried again after this long.
const TRY_AGAIN: Duration = Duration::from_secs(10 * 60);
/// One that waits for the person's answer goes on soon after they gave it.
const ANSWERED: Duration = Duration::from_secs(60);
static COULD_NOT: Mutex<Option<(Texts, Instant, NotSyncedWhy)>> = Mutex::new(None);

/// One pass with the library's folder. The caller has seen that Wenlan
/// writes the tools' rules on this computer.
pub(crate) async fn library_tick(state: &SharedState, db: &wenlan_core::db::MemoryDB) {
    // A step already changing the rules goes first.
    let Ok(_serial) = crate::skill_grow::SKILLS_MUTATION_LOCK.try_lock() else {
        return;
    };
    if let Err(error) = pass(state, db).await {
        tracing::warn!("[rules] the library's rules wait for the next pass: {error:#}");
    }
    if let Err(error) = skills_pass(db).await {
        tracing::warn!("[skills] the library's skills wait for the next pass: {error:#}");
    }
}

async fn pass(state: &SharedState, db: &wenlan_core::db::MemoryDB) -> Result<()> {
    let Some((take, seen)) = exchange(db).await? else {
        return Ok(());
    };
    if take.is_empty() {
        to_come("rules to come", Vec::new());
        return Ok(());
    }
    if waited_too_little(&take) {
        return Ok(());
    }
    let generated = tool_lines_within(state, LIBRARY_WAIT).await?;
    let taking = take.clone();
    let result = tokio::task::spawn_blocking(move || {
        let setup = rendering_setup()?;
        let session = RenderSession::new(&setup.binary);
        setup.take_library_rules(taking, &seen, &generated, &|tool, text| {
            setup.render_member_rule(&session, tool, text)
        })
    })
    .await?;
    let why = result.as_ref().err().map(why_not);
    *COULD_NOT.lock().unwrap_or_else(|error| error.into_inner()) =
        why.map(|why| (take, Instant::now(), why));
    let stays = why.map(|why| NotSynced {
        kind: NotSyncedKind::Rules,
        name: String::new(),
        why,
    });
    to_come("rules to come", stays.into_iter().collect());
    result?;
    // Remember what arrived at once: a line the person deletes next is
    // deleted, not still to come.
    exchange(db).await.map(|_| ())
}

/// Why what arrived could not be written: the person has not answered an edit
/// in a tool's rule file here, or something else.
pub(super) fn why_not(error: &anyhow::Error) -> NotSyncedWhy {
    if error.is::<NeedsReviewFirst>() {
        NotSyncedWhy::NeedsAnswer
    } else {
        NotSyncedWhy::NotWritten
    }
}

/// Wenlan does not write the tools' rules here, so none are looked at and
/// nothing is said about them.
pub(crate) fn library_rules_off() {
    for by in ["rules", "skills", "rules to come", "skills to come"] {
        to_come(by, Vec::new());
    }
}

async fn skills_pass(db: &wenlan_core::db::MemoryDB) -> Result<()> {
    let settings = wenlan_core::shared_space::settings_path();
    let exchange = || async {
        let mine = tokio::task::spawn_blocking(|| {
            let registry = wenlan_core::skill_registry::default_wenlan_root();
            crate::rulesync_routes::held_skills::skills_for_library(&pages_setup()?, &registry)
        })
        .await??;
        anyhow::Ok(shared_skills::exchange(db, &settings, &mine).await?)
    };
    let found = exchange().await?;
    if !found.settled.is_empty() {
        tokio::task::spawn_blocking(move || {
            let from = wenlan_types::rulesync_skill::FROM_LIBRARY;
            crate::rulesync_registry::withdraw_ai_skills(
                &pages_setup()?,
                from,
                false,
                &found.settled,
            )
        })
        .await??;
    }
    let mut passed_on = false;
    let mut waits = Vec::new();
    for offer in found.offers {
        let taking = offer.clone();
        let taken = tokio::task::spawn_blocking(move || {
            let files = taking.files.into_iter();
            let files = files.map(|(path, text)| (PathBuf::from(path), text.into_bytes()));
            crate::rulesync_registry::offer_from_library(
                &pages_setup().map_err(server_error)?,
                &taking.name,
                files.collect(),
            )
        })
        .await?;
        match taken {
            Ok(_) => {
                shared_skills::offered(db, &offer).await?;
                passed_on = true;
            }
            Err(error) => {
                tracing::info!("[skills] {} waits: {error}", offer.name);
                waits.push(NotSynced {
                    kind: NotSyncedKind::Skill,
                    name: offer.name,
                    why: NotSyncedWhy::NotWritten,
                });
            }
        }
    }
    to_come("skills to come", waits);
    // What was just taken is not later mistaken for a change made here.
    if passed_on {
        exchange().await?;
    }
    Ok(())
}

/// Say in the library's status what does not come along.
fn to_come(by: &'static str, what: Vec<NotSynced>) {
    let settings = wenlan_core::shared_space::settings_path();
    wenlan_core::shared_space::say_not_synced(&settings, by, what);
}

/// The person's rules here and the library folder put in step: what the
/// rules here should change to, and the rules that was worked out from.
async fn exchange(db: &wenlan_core::db::MemoryDB) -> Result<Option<(Texts, RulesHere)>> {
    let settings = wenlan_core::shared_space::settings_path();
    let Some(seen) = tokio::task::spawn_blocking(|| rules_here(&pages_setup()?)).await?? else {
        return Ok(None);
    };
    let take = shared::exchange(db, &settings, seen.0.as_ref(), &seen.1).await?;
    Ok(take.map(|take| (take, seen)))
}

fn waited_too_little(take: &Texts) -> bool {
    COULD_NOT
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .is_some_and(|(same, at, why)| {
            let waits = if *why == NotSyncedWhy::NeedsAnswer {
                ANSWERED
            } else {
                TRY_AGAIN
            };
            same == take && at.elapsed() < waits
        })
}

/// The person's rules here, and the parts that stay as they are.
pub(super) type RulesHere = (Option<Texts>, BTreeSet<Part>);

/// The person's rules as they are here, and the parts that stay as they are:
/// a tool that keeps its own version of its rules. The rules are `None` when
/// Wenlan has none here yet; the answer is `None` while a change to them is
/// not finished.
pub(super) fn rules_here(setup: &Setup) -> Result<Option<RulesHere>> {
    let Some(manifest) = setup.load_if_present()? else {
        return Ok(Some((None, BTreeSet::new())));
    };
    if settled(&manifest).is_err() {
        return Ok(None);
    }
    let master = materialize_confirmed_tool_overrides(&manifest, &setup.home);
    let tool = |tool: &String| Part::Layer(PersonalRuleLayer::Tool { tool: tool.clone() });
    let kept: BTreeSet<Part> = master.kept_own_rule_files.iter().map(tool).collect();
    let mut texts = Texts::from([(
        Part::Layer(PersonalRuleLayer::Shared),
        master.shared.clone(),
    )]);
    for (id, text) in &master.overlays {
        texts.insert(tool(id), text.clone());
    }
    for (name, item) in &master.read_when_needed {
        let layer = PersonalRuleLayer::ReadWhenNeeded { name: name.clone() };
        texts.insert(Part::Layer(layer), item.document());
    }
    if !manifest.adopted && texts.values().all(|text| text.trim().is_empty()) {
        return Ok(Some((None, kept)));
    }
    let undone = manifest
        .auto_undone
        .iter()
        .map(|entry| format!("{entry}\n"));
    texts.insert(Part::Undone, undone.collect());
    texts.retain(|part, _| !kept.contains(part));
    Ok(Some((Some(texts), kept)))
}

impl Setup {
    /// Write what another computer changed, unless the rules here are no
    /// longer the ones in `seen`: the next pass works it out again.
    pub(super) fn take_library_rules(
        &self,
        mut take: Texts,
        seen: &RulesHere,
        generated: &crate::skill_grow::ToolFileLines,
        render: &impl Fn(&str, &str) -> Result<SkillFiles>,
    ) -> Result<()> {
        let _lock = self.lock()?;
        if rules_here(self)?.as_ref() != Some(seen) {
            tracing::info!(
                "[rules] they changed here just now; the library's wait for the next pass"
            );
            return Ok(());
        }
        let mut manifest = self.load_if_present()?.unwrap_or_else(empty_manifest);
        if let Some(undone) = take.remove(&Part::Undone) {
            let before = manifest.auto_undone.len();
            for entry in undone.split_terminator('\n') {
                if manifest.auto_undone.len() < MAX_UNDONE {
                    manifest.auto_undone.insert(entry.to_owned());
                }
            }
            if manifest.auto_undone.len() != before {
                self.save(&manifest)?;
            }
        }
        let edits: Vec<PersonalRuleEdit> = take
            .into_iter()
            .filter_map(|(part, text)| match part {
                Part::Undone => None,
                Part::Layer(layer) => {
                    let item = matches!(layer, PersonalRuleLayer::ReadWhenNeeded { .. });
                    if item && !text.is_empty() {
                        // One written wrong leaves the others to be taken.
                        ReadWhenNeeded::parse_document(&text).ok()?;
                    }
                    Some(PersonalRuleEdit {
                        layer,
                        remove: item && text.is_empty(),
                        text,
                    })
                }
            })
            .collect();
        if edits.is_empty() {
            return Ok(());
        }
        let prepared = self.prepare_plan(
            &manifest,
            PlanEdits {
                edits: &edits,
                pages: None,
                restore: None,
                skip_also: false,
                by_wenlan: true,
            },
            generated,
            None,
            render,
        )?;
        if !prepared.plan.blocked_tools.is_empty() {
            bail!("{}", prepared.plan.blocked_tools.join(" "));
        }
        let plan = remember_plan(self, prepared, edits, None, None, true)?;
        let mut held = find_plan(self, &plan.id, false)?;
        held.auto = Some(AutoUpdate {
            by_wenlan: true,
            from_library: true,
            record: None,
            undo: None,
            undo_kept: BTreeSet::new(),
        });
        let result = self.commit_rule_plan(&held, generated, Answer::default(), render);
        self.settle_plan(&plan.id, false, result)?;
        Ok(())
    }
}
