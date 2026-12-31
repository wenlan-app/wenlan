// SPDX-License-Identifier: Apache-2.0
//! Save and review authored skill bundles before the personal applier delivers them.

use std::collections::{BTreeMap, BTreeSet};
use std::io::ErrorKind;
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use axum::{http::HeaderMap, Json};
use cap_fs_ext::DirExt as _;
use cap_std::fs::Dir;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_core::rulesync_adopt::{
    skip_skill_asset, MAX_ADOPTED_SKILL_BYTES, MAX_ADOPTED_SKILL_DEPTH, MAX_ADOPTED_SKILL_ENTRIES,
};
use wenlan_core::rulesync_personal::credentials::{
    contains_credential_bytes, CREDENTIAL_FILE_REASON,
};
use wenlan_core::rulesync_personal::{self, fingerprint};
use wenlan_core::rulesync_renderer::RenderSession;
use wenlan_core::rulesync_skill::{self as skills, SkillFiles};
use wenlan_core::skill_registry;
use wenlan_types::personal_rules::WebSuggestionStatus;
use wenlan_types::rulesync::RulesSetupCode as Code;
use wenlan_types::rulesync::RulesSyncReport;
use wenlan_types::rulesync_skill::{
    SaveSkillQuery, SaveSkillRequest, SaveSkillResult, SavedSkillScope, SavedSkillTool,
    SkillDeliveryChange, SkillDeliveryFile, SkillDeliveryPreview, SkillPermissionChange,
    SkillProposal, SkillProposalChanges, SkillProposalOrigin, SkillProposalsResponse,
    SkillReviewAction, SkillReviewRequest, SkillUndo, WithdrawSkillsRequest,
    WithdrawSkillsResponse, PENDING_SKILLS_COMMAND, SKILL_CHANGED_SINCE_READ, SKILL_UNCHANGED,
};
use wenlan_types::skill_registry::{InstalledSkill, InstalledSkillRow, Scope, Verdict};

use crate::error::ServerError;
use crate::route_registry::{get, post, TrackedRouter};
use crate::rulesync_apply::{ApplyOutcome, FileMode, FileRoot, Snapshot};
use crate::rulesync_routes::{
    require_local_person, Setup, SkillPackages, SkillReviewDelivery, UnsupportedRulesyncState,
};
use crate::state::SharedState;

#[derive(Debug)]
pub(crate) struct MissingSkillCopy;
impl std::fmt::Display for MissingSkillCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This tool's copy of the skill is missing. Run `wenlan rules status --sync` to review it.")
    }
}
impl std::error::Error for MissingSkillCopy {}
#[cfg(test)]
pub(crate) use renders::all_renderers;
use renders::CardRenders;

const SKILL_STATE: &str = "skills.json";
const SKILL_BLOBS: &str = "skills-blobs";
const SKILL_STATE_FORMAT: u32 = 2;
const MAX_AGENT_PROPOSALS: usize = 40;
/// How many new one-tool skills are drafted for "Use in all tools". Past
/// this, one is taken in the older way.
const MAX_QUIET_DRAFTS: usize = 200;

#[path = "rulesync_skill_ai_tool.rs"]
pub(crate) mod ai_tool;
#[path = "rulesync_skill_renders.rs"]
mod renders;
#[path = "rulesync_skill_sent.rs"]
mod sent;
#[path = "rulesync_skill_twin.rs"]
mod twin;
#[cfg(test)]
pub(crate) use sent::flow_agent_save_where;
pub(crate) use sent::{
    flow_agent_save, is_sent_edit, may_send_edit, send_tool_edits, send_tool_edits_left_for,
    sent_edit_lines, undo_sent_edit, untold_skills,
};
pub(crate) use twin::TakenIn;

pub(crate) fn register(router: TrackedRouter<SharedState>) -> TrackedRouter<SharedState> {
    router
        .route("/api/skills/registry/save", post(save_skill))
        .route("/api/skills/registry/proposals", get(proposals))
        .route("/api/skills/registry/review", post(review_skill))
        .route(
            "/api/skills/registry/ai-tool/waiting",
            get(ai_tool::waiting),
        )
        .route("/api/skills/registry/ai-tool/answer", post(ai_tool::answer))
        .route("/api/skills/registry/withdraw", post(withdraw_skills))
}

/// The daemon does not listen beyond this computer.
fn listens_only_here() -> bool {
    matches!(
        crate::security::bind_scope_from_env(),
        crate::security::BindScope::Unset | crate::security::BindScope::Loopback
    )
}

pub(crate) fn require_personal_scope(headers: &HeaderMap) -> Result<(), ServerError> {
    if !rulesync_personal::enabled() {
        return Err(ServerError::ValidationError(
            wenlan_core::rulesync_personal::SYNC_OFF.into(),
        ));
    }
    if !listens_only_here() {
        return Err(ServerError::ValidationError(
            "change personal skills through the local daemon".into(),
        ));
    }
    if [
        crate::space_header::HEADER_NAME,
        crate::space_header::HEADER_NAME_LEGACY,
    ]
    .into_iter()
    .any(|name| headers.contains_key(name))
    {
        return Err(ServerError::ValidationError(
            "a Space-bound connection cannot change personal skills".into(),
        ));
    }
    Ok(())
}

pub(crate) enum Submitter {
    Person,
    Agent(String),
}

/// Who is saving. `x-agent-name` is declared by the caller itself: it names
/// the tool in the person's list and guards against mistakes, it is not a
/// security boundary (any local program can send any name; the person's own
/// answer is what makes a change take effect for a skill that asks).
fn submitter(headers: &HeaderMap) -> Result<Submitter, ServerError> {
    if crate::memory_routes::caller_is_person(headers) {
        return Ok(Submitter::Person);
    }
    crate::agent_presence::agent_name_header(headers)
        .map(str::trim)
        .filter(|name| {
            !name.is_empty()
                && name.len() <= 128
                && skill_registry::printable(name) == *name
                && *name != wenlan_types::rulesync_skill::FROM_LIBRARY
        })
        .map(|name| Submitter::Agent(name.into()))
        .ok_or_else(|| {
            ServerError::ValidationError(
                "use a named AI tool or the person's terminal to save a skill".into(),
            )
        })
}

async fn save_skill(
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<SaveSkillQuery>,
    Json(request): Json<SaveSkillRequest>,
) -> Result<Json<SaveSkillResult>, ServerError> {
    require_personal_scope(&headers)?;
    let caller = submitter(&headers)?;
    work_on_disk(move || {
        save_skill_on(
            &Setup::system().map_err(validation)?,
            caller,
            request,
            query.read_version.as_deref(),
        )
    })
    .await
}

/// The save behind `save_skill`, on any setup.
pub(crate) fn save_skill_on(
    setup: &Setup,
    caller: Submitter,
    request: SaveSkillRequest,
    read_version: Option<&str>,
) -> Result<SaveSkillResult, ServerError> {
    let files = skills::uploaded_files(&request).map_err(validation)?;
    match caller {
        Submitter::Person => {
            let lock = setup.lock().map_err(failed_store)?;
            let mut store = SkillStore::open(&setup.data).map_err(failed_store)?;
            store.state.flowed.retain(|old| old.name != request.name);
            refuse_installed_name(&request.name).map_err(conflict)?;
            if store.state.review_holds.contains_key(&request.name) {
                return Err(conflict(anyhow::anyhow!(
                        "Finish the interrupted skill review listed by `{PENDING_SKILLS_COMMAND}` before saving this skill."
                    )));
            }
            let unchanged = store
                .state
                .keep_person_save(&request.name, request.scope, files);
            store.save().map_err(failed_store)?;
            drop(lock);
            // The person's own edit through Wenlan: a skill they share
            // with their team takes the team's copy along.
            crate::team_routes::skills::follow_person_edit(&request.name);
            Ok(saved(request.name, unchanged))
        }
        Submitter::Agent(agent) => agent_saves(
            setup,
            agent,
            request.name,
            request.scope,
            files,
            read_version,
        ),
    }
}

/// A skill another computer of the person has, through the library: a plain
/// one goes to the tools here with Undo, any other waits for the person, the
/// same as an AI tool's save.
pub(crate) fn offer_from_library(
    setup: &Setup,
    name: &str,
    files: SkillFiles,
) -> Result<SaveSkillResult, ServerError> {
    wenlan_core::rulesync_skill::preview(name, &files).map_err(validation)?;
    let (by, scope) = (
        wenlan_types::rulesync_skill::FROM_LIBRARY.to_owned(),
        SavedSkillScope::Shared,
    );
    agent_saves(setup, by, name.to_owned(), scope, files, None)
}

fn agent_saves(
    setup: &Setup,
    agent: String,
    name: String,
    scope: SavedSkillScope,
    files: SkillFiles,
    read_version: Option<&str>,
) -> Result<SaveSkillResult, ServerError> {
    let lock = setup.lock().map_err(failed_store)?;
    let mut store = SkillStore::open(&setup.data).map_err(failed_store)?;
    if let Some(read) = read_version.filter(|read| store.state.changed_since(read, &name, &files)) {
        // Where the tools keep another text than the saved one, `read_skill`
        // gives theirs: who read that one read today's.
        let shown = crate::rulesync_routes::shown_version(setup, &name).map_err(failed_store)?;
        if shown.as_deref() != Some(read) {
            return Err(conflict(anyhow::anyhow!(SKILL_CHANGED_SINCE_READ)));
        }
    }
    let outdated = store.state.tell_outdated(&agent, &name, false);
    // The same skill under another name is the one already
    // there: no second card for it (UX-SKILL-50).
    if let Some(same) = store.state.same_skill_elsewhere(&name, &files) {
        if outdated {
            store.save().map_err(failed_store)?;
        }
        return Ok(with_outdated(same, outdated));
    }
    let draft = Draft {
        base: store.state.revision(&name).map_err(failed_store)?,
        name,
        scope,
        source: Candidate::Agent { agent, files },
        web: None,
        twin: None,
        same: Vec::new(),
    };
    let proposal = store.state.propose_agent(draft).map_err(conflict)?;
    store.save().map_err(failed_store)?;
    drop(lock);
    // A plain change to a skill the person holds goes on by
    // itself and is listed with Undo (UX-SKILL-50).
    let session = RenderSession::new(&setup.binary);
    let renders = CardRenders::new(|renderers: &[&str], skills: &SkillPackages| {
        setup.render_skills_for(&session, renderers, skills)
    });
    Ok(
        match sent::flow_agent_save(setup, &proposal.id, |target, skills| {
            renders.render(target, skills)
        }) {
            Ok(written) => {
                let undo = written.as_ref().map(|sent| sent.undo.clone());
                let message = written.as_ref().map_or_else(
                    || SKILL_UNCHANGED.to_owned(),
                    |sent| sent.told(&proposal.name),
                );
                with_outdated(
                    with_undo(
                        saved_with_delivery(
                            proposal.name,
                            RulesSyncReport {
                                written: written.map_or_else(Vec::new, |sent| sent.written),
                                blocked: Vec::new(),
                                blocked_codes: Vec::new(),
                                notice_codes: Vec::new(),
                                kept_in_place: Vec::new(),
                                proposals: Vec::new(),
                                bring_in_undo_id: None,
                                left_as_edited: Vec::new(),
                                message,
                            },
                        ),
                        undo,
                    ),
                    outdated,
                )
            }
            Err(error) => {
                // The question as the person sees it, with any other
                // version waiting beside it.
                let shown = SkillStore::open(&setup.data)
                    .and_then(|store| {
                        let enrolled = setup.enrolled_target_ids()?;
                        let draft = store
                            .state
                            .proposals
                            .get(&proposal.id)
                            .context("this skill proposal is no longer current")?;
                        store.state.show(
                            setup,
                            &proposal.id,
                            draft,
                            &enrolled,
                            &HeldSkills::default(),
                        )
                    })
                    .unwrap_or(proposal);
                // Why it asks is for the person's list: the AI tool
                // that saved is only told a question waits.
                let mut shown = shown;
                if error.downcast_ref::<sent::DeliveryFailure>().is_some() {
                    sent::remember_failure(&shown.id, &error);
                    shown.hold = sent::delivery_hold(&shown.id);
                } else {
                    tracing::debug!(%error, "An AI tool's skill save stays a question");
                    sent::remember_hold(&shown.id);
                    shown.hold = None;
                }
                for other in &mut shown.other_versions {
                    other.hold = None;
                }
                SaveSkillResult::Proposed {
                    outdated,
                    proposal: shown,
                }
            }
        },
    )
}

/// SKILL.md without its frontmatter or trailing blank space, when it has text.
fn skill_md_body(files: &SkillFiles) -> Option<&str> {
    let text = std::str::from_utf8(files.get(Path::new("SKILL.md"))?).ok()?;
    let body = text
        .strip_prefix("---\n")
        .and_then(|rest| rest.split_once("\n---\n"))
        .map_or(text, |(_, body)| body)
        .trim_end();
    (!body.is_empty()).then_some(body)
}

async fn proposals(headers: HeaderMap) -> Result<Json<SkillProposalsResponse>, ServerError> {
    require_personal_scope(&headers)?;
    require_local_person(&headers)?;
    work_on_disk(move || {
        let setup = Setup::system().map_err(validation)?;
        let enrolled = setup.enrolled_target_ids().map_err(failed_store)?;
        Ok(SkillProposalsResponse {
            proposals: pending_skill_reviews(&setup, &enrolled).map_err(failed_store)?,
        })
    })
    .await
}

/// The skill cards waiting for the person. `enrolled` holds the personal
/// target ids the setup delivers to now, for a web card's `reaches_tools`.
pub(crate) fn pending_skill_reviews(
    setup: &Setup,
    enrolled: &BTreeSet<&str>,
) -> Result<Vec<SkillProposal>> {
    if !setup.data.try_exists()? {
        return Ok(Vec::new());
    }
    let state = SkillStore::open(&setup.data)?.state;
    // What Wenlan holds is read once for the whole list.
    let held = HeldSkills::default();
    state
        .proposals
        .iter()
        .filter(|(id, _)| !state.quiet.contains(*id))
        .map(|(id, draft)| state.show(setup, id, draft, enrolled, &held))
        .collect()
}

pub(crate) fn has_pending_skill_reviews(data: &Path) -> Result<bool> {
    let store = SkillStore::open(data)?;
    let state = &store.state;
    Ok(
        state.proposals.keys().any(|id| !state.quiet.contains(id))
            || !state.review_holds.is_empty(),
    )
}

pub(crate) fn has_waiting_agent_save(data: &Path) -> Result<bool> {
    if !data.try_exists()? {
        return Ok(false);
    }
    Ok(SkillStore::open(data)?
        .state
        .proposals
        .values()
        .any(|draft| {
            matches!(draft.source, Candidate::Agent { .. })
                && draft.scope == SavedSkillScope::Shared
                && draft.web.is_none()
        }))
}

/// The ids of every skill card still waiting for the person.
pub(crate) fn skill_proposal_ids(data: &Path) -> Result<BTreeSet<String>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    let state = SkillStore::open(data)?.state;
    Ok(state
        .proposals
        .into_keys()
        .filter(|id| !state.quiet.contains(id))
        .collect())
}

/// Suggestions Wenlan set aside because the saved skill changed after them:
/// one line for each skill (UX-SKILL-50).
pub(crate) fn outdated_skill_lines(
    data: &Path,
) -> Result<Vec<wenlan_types::rulesync::SkillSetAsideLine>> {
    if !data.try_exists()? {
        return Ok(Vec::new());
    }
    let mut lines = Vec::<wenlan_types::rulesync::SkillSetAsideLine>::new();
    for item in SkillStore::open(data)?.state.outdated {
        if let Some(line) = lines.iter_mut().find(|line| line.name == item.name) {
            // The newest one names the line: an older one leaving the list
            // does not tell it again.
            line.id = item.id;
            line.count += 1;
        } else {
            lines.push(wenlan_types::rulesync::SkillSetAsideLine {
                id: item.id,
                name: item.name,
                count: 1,
            });
        }
    }
    Ok(lines)
}

pub(crate) fn outdated_web_ids(data: &Path) -> Result<BTreeSet<String>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    Ok(SkillStore::open(data)?
        .state
        .outdated
        .into_iter()
        .filter_map(|item| item.web.then_some(item.id))
        .collect())
}

/// Set-aside suggestions for one opened skill: how many, and the newest one.
pub(crate) fn outdated_skill_for(
    setup: &Setup,
    name: &str,
) -> Result<Option<wenlan_types::held_skills::HeldSkillSetAside>> {
    if !setup.data.try_exists()? {
        return Ok(None);
    }
    let state = SkillStore::open(&setup.data)?.state;
    let items: Vec<_> = state
        .outdated
        .iter()
        .filter(|item| item.name == name)
        .collect();
    let Some(newest) = items
        .iter()
        .enumerate()
        .max_by_key(|(index, item)| (item.at, *index))
        .map(|(_, item)| *item)
    else {
        return Ok(None);
    };
    let proposal = state
        .outdated_drafts
        .get(&newest.id)
        .map(|draft| {
            state.show_one(
                setup,
                &newest.id,
                draft,
                &setup.enrolled_target_ids()?,
                &HeldSkills::default(),
            )
        })
        .transpose()?;
    Ok(Some(wenlan_types::held_skills::HeldSkillSetAside {
        count: items.len(),
        at: newest.at,
        newest: proposal,
    }))
}

#[cfg(test)]
pub(crate) fn expire_outdated_for_test(data: &Path) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    for item in &mut store.state.outdated {
        item.at = 0;
    }
    store.save()?;
    Ok(())
}

#[cfg(test)]
pub(crate) fn forget_outdated_content_for_test(data: &Path) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    store.state.outdated_drafts.clear();
    store.save()?;
    Ok(())
}

/// What a web app's skill suggestion is checked against: the saved skill's
/// current files, or `None` for a new skill.
pub(crate) struct WebSkillBase<'a> {
    pub files: Option<&'a SkillFiles>,
    root: &'a FileRoot,
}

/// Bounds on looking for an earlier `SKILL.md` among the kept bytes.
const MAX_EARLIER_BLOBS: usize = 4096;
const MAX_EARLIER_SKILL_MD_BYTES: usize = 1024 * 1024;

impl WebSkillBase<'_> {
    /// An earlier `SKILL.md` of this saved skill: the kept bytes that, put
    /// in place of today's `SKILL.md` beside today's other files, make files
    /// `matches` accepts. The store keeps the bytes of every copy it saved
    /// under their hash, so an earlier version whose other files are
    /// today's is found here. `None` when no kept bytes match.
    pub(crate) fn earlier_skill_md(
        &self,
        matches: impl Fn(&SkillFiles) -> bool,
    ) -> Option<Vec<u8>> {
        let files = self.files?;
        let blobs = self.root.children(Path::new(SKILL_BLOBS)).ok()?;
        if blobs.len() > MAX_EARLIER_BLOBS {
            return None;
        }
        let skill_md = PathBuf::from("SKILL.md");
        let mut candidate = files.clone();
        for blob in blobs {
            let Ok(Snapshot::File { bytes, .. }) = self.root.read_private(&blob, None) else {
                continue;
            };
            if bytes.len() > MAX_EARLIER_SKILL_MD_BYTES || std::str::from_utf8(&bytes).is_err() {
                continue;
            }
            candidate.insert(skill_md.clone(), bytes);
            if matches(&candidate) {
                return candidate.remove(&skill_md);
            }
        }
        None
    }
}

/// What `check` decided for a web skill suggestion.
pub(crate) struct WebSkillCheck {
    /// The `SKILL.md` the card proposes.
    pub skill_md: Vec<u8>,
    /// The skill changed after the version the app read.
    pub base_changed: bool,
    /// The app's edit and the skill's newer lines touch the same lines.
    pub base_conflict: bool,
}

/// File a web app's `SKILL.md` as an agent card for the person. `check`
/// sees the saved skill's current files and returns the `SKILL.md` to
/// propose and whether the app's base version is stale, or refuses; nothing
/// is written on an error. Returns the card id.
pub(crate) fn propose_web_skill(
    setup: &Setup,
    registry_root: &Path,
    adopted: &BTreeSet<String>,
    name: &str,
    app: &str,
    check: impl FnOnce(WebSkillBase<'_>) -> Result<WebSkillCheck>,
) -> Result<String> {
    use crate::rulesync_routes::web_suggestions::WebRefusal;
    let _lock = setup.lock_quick()?;
    if adopted.contains(name) || skill_registry::read_record(registry_root, name).is_some() {
        return Err(WebRefusal::NOT_SAVED.into());
    }
    let mut store = SkillStore::open(&setup.data)?;
    if store.state.review_holds.contains_key(name) {
        return Err(WebRefusal::REVIEW_INTERRUPTED.into());
    }
    let skill_path = PathBuf::from("SKILL.md");
    let (scope, files, checked) = match store.state.kept.get(name) {
        Some(variants) => {
            let (scope, current) = match (&variants.shared, variants.tools.len()) {
                (Some(files), _) => (SavedSkillScope::Shared, files),
                (None, 1) => {
                    let (tool, files) = variants.tools.iter().next().expect("one tool variant");
                    (SavedSkillScope::Tool { tool: *tool }, files)
                }
                _ => return Err(WebRefusal::SCOPE.into()),
            };
            let checked = check(WebSkillBase {
                files: Some(current),
                root: &store.root,
            })?;
            // Keep the saved skill's other files: the app sends only SKILL.md,
            // and accepting the card replaces the whole saved copy.
            let mut files = current.clone();
            files.insert(skill_path, checked.skill_md.clone());
            (scope, files, checked)
        }
        None => {
            let checked = check(WebSkillBase {
                files: None,
                root: &store.root,
            })?;
            (
                SavedSkillScope::Shared,
                BTreeMap::from([(skill_path, checked.skill_md.clone())]),
                checked,
            )
        }
    };
    let draft = Draft {
        base: store.state.revision(name)?,
        name: name.to_owned(),
        scope,
        source: Candidate::Agent {
            agent: app.to_owned(),
            files,
        },
        web: Some(WebDraft {
            base_changed: checked.base_changed,
            base_conflict: checked.base_conflict,
        }),
        twin: None,
        same: Vec::new(),
    };
    let proposal = store.state.propose_agent(draft)?;
    store.save()?;
    Ok(proposal.id)
}

/// Remove a web card that was just filed, when its record could not be kept.
pub(crate) fn discard_web_skill(setup: &Setup, id: &str) -> Result<()> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    if store
        .state
        .proposals
        .get(id)
        .is_some_and(|draft| draft.web.is_some())
    {
        store.state.proposals.remove(id);
        store.save()?;
    }
    Ok(())
}

/// Take back waiting skills or tell `agent` once that an outdated suggestion
/// has already been set aside (`web`: suggested from a web app). Nothing
/// reaches or leaves any tool.
pub(crate) fn withdraw_ai_skills(
    setup: &Setup,
    agent: &str,
    web: bool,
    names: &[String],
) -> Result<WithdrawSkillsResponse> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let withdrawn = store.state.withdraw_agent(agent, web, names);
    let mut outdated: Vec<String> = Vec::new();
    for name in names {
        if !withdrawn.contains(name)
            && !outdated.contains(name)
            && store.state.tell_outdated(agent, name, web)
        {
            outdated.push(name.clone());
        }
    }
    let mut not_waiting: Vec<String> = Vec::new();
    for name in names {
        if !withdrawn.contains(name) && !outdated.contains(name) && !not_waiting.contains(name) {
            not_waiting.push(name.clone());
        }
    }
    if !withdrawn.is_empty() || !outdated.is_empty() {
        store.save()?;
    }
    Ok(WithdrawSkillsResponse {
        withdrawn,
        not_waiting,
        outdated,
    })
}

/// A local AI tool takes back its own waiting suggestions. The person
/// declines a card instead; this is only for the tool that sent it.
async fn withdraw_skills(
    headers: HeaderMap,
    Json(request): Json<WithdrawSkillsRequest>,
) -> Result<Json<WithdrawSkillsResponse>, ServerError> {
    require_personal_scope(&headers)?;
    let Submitter::Agent(agent) = submitter(&headers)? else {
        return Err(ServerError::ValidationError(
            "Decline a waiting skill on the Skills page or with `wenlan skills review`; withdrawing is for the AI tool that suggested it.".into(),
        ));
    };
    work_on_disk(move || {
        let setup = Setup::system().map_err(validation)?;
        withdraw_ai_skills(&setup, &agent, false, &request.names).map_err(failed_store)
    })
    .await
}

async fn review_skill(
    headers: HeaderMap,
    Json(request): Json<SkillReviewRequest>,
) -> Result<Json<SaveSkillResult>, ServerError> {
    require_personal_scope(&headers)?;
    require_local_person(&headers)?;
    work_on_disk(move || {
        let setup = Setup::system().map_err(validation)?;
        let session = RenderSession::new(&setup.binary);
        let renders = CardRenders::new(|renderers: &[&str], skills: &SkillPackages| {
            setup.render_skills_for(&session, renderers, skills)
        });
        review_and_settle(&setup, request, refuse_installed_name, |target, skills| {
            renders.render(target, skills)
        })
    })
    .await
}

/// Answer one card for the person, then record that answer for a web app's
/// suggestion once the setup lock is released.
pub(crate) fn review_and_settle(
    setup: &Setup,
    request: SkillReviewRequest,
    check_name: fn(&str) -> Result<()>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SaveSkillResult, ServerError> {
    let id = request.id.clone();
    let result = review_locked(setup, request, check_name, render)?;
    let status = match &result {
        SaveSkillResult::Saved { .. } => Some(WebSuggestionStatus::Accepted),
        SaveSkillResult::Dismissed { .. } => Some(WebSuggestionStatus::Declined),
        _ => None,
    };
    if let Some(status) = status {
        crate::rulesync_routes::web_suggestions::settle(setup, &id, status);
    }
    Ok(result)
}

fn review_locked(
    setup: &Setup,
    request: SkillReviewRequest,
    check_name: fn(&str) -> Result<()>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SaveSkillResult, ServerError> {
    // A preview only reads: it writes nothing, and the answer that follows it
    // checks its token under the lock. Cards check what they change side by
    // side, not one after another behind each other's lock.
    let _lock = if request.action == SkillReviewAction::Preview {
        None
    } else {
        Some(setup.lock().map_err(failed_store)?)
    };
    let mut store = SkillStore::open(&setup.data).map_err(failed_store)?;
    if request.action == SkillReviewAction::Dismiss {
        let mut answer = sent::capture_answer(&store.state, &request.id, true);
        let declined_before = store.state.declined.len();
        let name = store
            .state
            .review(
                &setup.home,
                request.id,
                request.action,
                request.scope,
                check_name,
            )
            .map_err(conflict)?;
        if let Some(mut receipt) = answer.take() {
            receipt.decline_added = store.state.declined.len() > declined_before;
            sent::record_answer(&mut store.state, receipt, Vec::new()).map_err(failed_store)?;
        }
        store.save().map_err(failed_store)?;
        return Ok(SaveSkillResult::Dismissed { name });
    }
    let answer = sent::capture_answer(&store.state, &request.id, false);
    let told = (request.action == SkillReviewAction::Accept)
        .then(|| sent::picked_text(setup, &store.state, &request.id, request.scope))
        .transpose()
        .map_err(conflict)?
        .flatten();
    let approved = prepare_skill_review(
        setup,
        &mut store,
        &request.id,
        request.scope,
        check_name,
        render,
        None,
    )
    .map_err(conflict)?;
    if request.action == SkillReviewAction::Preview {
        return Ok(SaveSkillResult::ReviewPreview {
            proposal: approved.proposal,
            delivery: approved.preview,
        });
    }
    store
        .state
        .flowed
        .retain(|old| old.name != approved.proposal.name || old.answer.is_some());
    if let Some(mut receipt) = answer.filter(|_| approved.scope == SavedSkillScope::Shared) {
        if receipt.previous.is_none() {
            receipt.adopted = setup
                .adopted_skill_folders(&approved.proposal.name)
                .map_err(failed_store)?;
        }
        sent::record_answer(
            &mut store.state,
            receipt,
            approved.delivery.tools.iter().copied().collect(),
        )
        .map_err(failed_store)?;
        if let Some(files) = store
            .state
            .kept
            .get(&approved.proposal.name)
            .and_then(|skill| skill.shared.as_ref())
        {
            let omitted = sent::left_out(
                setup,
                &approved.proposal.name,
                files,
                &approved.delivery.tools,
            )
            .map_err(failed_store)?;
            if let Some(record) = store.state.flowed.last_mut() {
                record.left_out = Some(omitted);
            }
        }
    }
    if let Some(told) = told {
        store.state.tell_sent(told);
    }
    accept_skill_review(setup, store, approved, request.token.as_deref())
}

/// Give each named skill that only one tool has to every tool: the answer
/// "Use in all tools" on that skill's line gives, one press each. The skill
/// then lives with the person's other shared skills, so a later edit in any
/// tool reaches the rest, and removing it leaves the folder it came from.
pub(crate) fn share_tool_skills(
    setup: &Setup,
    names: Vec<String>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> (wenlan_types::skill_registry::SkillImportResult, Vec<String>) {
    let mut result = wenlan_types::skill_registry::SkillImportResult {
        imported: Vec::new(),
        failed: Vec::new(),
        now_in: Default::default(),
    };
    // Names with no single new-skill folder to share: the caller takes them
    // in the way it did before.
    let mut elsewhere = Vec::new();
    for name in names {
        match share_tool_skill(setup, &name, &render) {
            Ok(true) => result.imported.push(name),
            Ok(false) => elsewhere.push(name),
            Err(error) => result.failed.push((name, format!("{error:#}"))),
        }
    }
    (result, elsewhere)
}

fn share_tool_skill(
    setup: &Setup,
    name: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<bool> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    // Only a new skill under a name Wenlan holds nothing for: any other
    // draft is a question with its own card.
    let quiet = &store.state.quiet;
    let mut found = store.state.proposals.iter().filter(|(id, draft)| {
        draft.name == name
            && quiet.contains(*id)
            && draft.web.is_none()
            && matches!(draft.source, Candidate::Tool { changes: None, .. })
    });
    // No waiting folder (its tool is not brought in, or its question was
    // dismissed), or one in two tools: not this path's to answer.
    let (Some((id, _)), None) = (found.next(), found.next()) else {
        return Ok(false);
    };
    let id = id.clone();
    // Sharing must never replace a skill Wenlan already holds under the name.
    ensure!(
        !store.state.kept.contains_key(name),
        "Wenlan already holds a skill of this name. Run `wenlan rules review` to choose"
    );
    refuse_installed_name(name)?;
    sent::require_connected_tool_folders(setup)?;
    let prepared = prepare_skill_review(
        setup,
        &mut store,
        &id,
        Some(SavedSkillScope::Shared),
        refuse_installed_name,
        render,
        None,
    )?;
    let token = prepared.preview.token.clone();
    accept_skill_review(setup, store, prepared, Some(&token))
        .map_err(|error| anyhow::anyhow!("{error}"))?;
    Ok(true)
}

/// A new skill the person put in one tool's folder by hand, which Wenlan
/// holds nothing for yet: the folders a sync left quiet (it asks nothing),
/// one per name. A name in two tools' folders is not listed: which copy goes
/// everywhere is the person's question (UX-SKILL-53).
pub(crate) struct NewToolSkill {
    pub name: String,
    pub tool: SavedSkillTool,
    pub folder: PathBuf,
}

pub(crate) fn new_tool_skills(data: &Path) -> Result<Vec<NewToolSkill>> {
    let store = SkillStore::open(data)?;
    let state = &store.state;
    let mut by_name: BTreeMap<&str, Vec<NewToolSkill>> = BTreeMap::new();
    for (id, draft) in &state.proposals {
        let Candidate::Tool {
            folder,
            snapshot,
            changes: None,
        } = &draft.source
        else {
            continue;
        };
        if !state.quiet.contains(id)
            || draft.web.is_some()
            || draft.twin.is_some()
            || state.kept.contains_key(&draft.name)
            || state.review_holds.contains_key(&draft.name)
        {
            continue;
        }
        by_name
            .entry(draft.name.as_str())
            .or_default()
            .push(NewToolSkill {
                name: draft.name.clone(),
                tool: snapshot.tool,
                folder: folder.clone(),
            });
    }
    Ok(by_name
        .into_values()
        .filter(|copies| copies.len() == 1)
        .flatten()
        .collect())
}

/// Drop the quiet draft of a new skill once Wenlan holds it.
pub(crate) fn forget_new_tool_skill(data: &Path, folder: &Path) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    let before = store.state.proposals.len();
    let ids: Vec<String> = store
        .state
        .proposals
        .iter()
        .filter(|(_, draft)| {
            matches!(&draft.source, Candidate::Tool { folder: at, .. } if at == folder)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in &ids {
        store.state.proposals.remove(id);
        store.state.quiet.remove(id);
    }
    if store.state.proposals.len() != before {
        store.save()?;
    }
    Ok(())
}

/// Drop the quiet draft of a new skill Wenlan does not take in, and leave
/// its folder alone until it changes, as a skill the person left in its tool
/// is: no sync drafts it again, and it holds no place among the quiet drafts.
pub(crate) fn settle_new_tool_skill(data: &Path, folder: &Path) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    let drafts: Vec<(String, String)> = store
        .state
        .proposals
        .iter()
        .filter_map(|(id, draft)| match &draft.source {
            Candidate::Tool {
                folder: at,
                snapshot,
                ..
            } if at == folder => Some(fingerprint(snapshot).map(|print| (id.clone(), print))),
            _ => None,
        })
        .collect::<Result<_>>()?;
    if drafts.is_empty() {
        return Ok(());
    }
    for (id, print) in drafts {
        store.state.proposals.remove(&id);
        store.state.quiet.remove(&id);
        store.state.ignored.insert(folder.to_owned(), print);
    }
    store.save().map(|_| ())
}

pub(crate) struct PreparedSkillReview {
    /// The question with the wording the person picked as its text, kept with
    /// the hold so an interrupted answer finishes with that same text.
    picked: Option<Draft>,
    proposal: SkillProposal,
    scope: SavedSkillScope,
    pub(crate) preview: SkillDeliveryPreview,
    pub(crate) delivery: SkillReviewDelivery,
}

pub(crate) fn prepare_skill_review(
    setup: &Setup,
    store: &mut SkillStore,
    id: &str,
    scope: Option<SavedSkillScope>,
    check_name: impl FnOnce(&str) -> Result<()>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
    // The tools a shared skill is delivered to now; all of them when None.
    recipients: Option<&BTreeSet<SavedSkillTool>>,
) -> Result<PreparedSkillReview> {
    let draft = store
        .state
        .proposals
        .get(id)
        .context("this skill proposal is no longer current")?;
    let held = store
        .state
        .review_holds
        .get(&draft.name)
        .filter(|hold| hold.proposal == id)
        .map(|hold| hold.scope);
    let scope = scope.or(held);
    // The person picked another tool's wording than the newest one.
    let picked = match scope {
        Some(SavedSkillScope::Tool { tool }) => twin::picked(&setup.home, draft, tool)?,
        _ => None,
    };
    if let Some(picked) = &picked {
        store.state.proposals.insert(id.to_owned(), picked.clone());
    }
    let draft = &store.state.proposals[id];
    let enrolled = setup.enrolled_target_ids()?;
    let mut proposal = store
        .state
        .show(setup, id, draft, &enrolled, &HeldSkills::default())?;
    // Tools that keep their own copy of this skill and take the newer one.
    let mut holders: BTreeSet<SavedSkillTool> = match (&draft.twin, draft.scope) {
        (Some(twin), SavedSkillScope::Tool { tool }) => twin.holders(tool),
        _ => BTreeSet::new(),
    };
    // Tools whose own copy holds this same change take it with it.
    if let SavedSkillScope::Tool { tool } = draft.scope {
        if !draft.same.is_empty() {
            holders.insert(tool);
            holders.extend(draft.same.iter().map(|copy| copy.tool));
        }
    }
    let scope = scope.unwrap_or(proposal.scope);
    proposal.scope = scope;
    let previously_reviewed = store
        .state
        .kept
        .get(&proposal.name)
        .map(|skill| Ok(skill.shared_reviewed.clone()))
        // Brought in from the tools with one text and not saved yet: those
        // that were given it. A tool with a text of its own is asked.
        .unwrap_or_else(|| match setup.adopted_skill_source(&proposal.name)? {
            Some(_) => setup.tools_given_skill(&proposal.name),
            None => Ok(BTreeSet::new()),
        })?;
    let cleared_overrides = if scope == SavedSkillScope::Shared {
        store
            .state
            .kept
            .get(&proposal.name)
            .map(|variants| variants.tools.keys().copied().collect())
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    let name = store.state.review(
        &setup.home,
        id.to_owned(),
        SkillReviewAction::Accept,
        Some(scope),
        check_name,
    )?;
    let sources = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| match scope {
            SavedSkillScope::Shared => recipients.is_none_or(|tools| tools.contains(&target.tool)),
            SavedSkillScope::Tool { tool } => tool == target.tool || holders.contains(&target.tool),
        })
        .map(|target| {
            (
                target.tool,
                store.state.sources_matching(target.tool, Some(&name)),
            )
        })
        .collect();
    let explicit_file_modes = proposal
        .changes
        .iter()
        .flat_map(|changes| &changes.permissions)
        .map(|change| PathBuf::from(&change.path))
        .collect();
    let mut delivery = setup
        .plan_skill_review(
            &sources,
            &store.state.approved_local,
            &explicit_file_modes,
            render,
        )
        .map_err(sent::delivery_error)?;
    if let SavedSkillScope::Tool { tool } = scope {
        let root = setup.home_files()?;
        for target in rulesync_personal::PERSONAL_TARGETS
            .iter()
            .filter(|target| target.tool == tool && enrolled.contains(target.id))
        {
            if root.read(target.folder(), false)? == Snapshot::Absent {
                delivery.report.block(
                    Code::ToolMissing,
                    format!(
                        "{}: The enrolled tool folder is unavailable.",
                        target.folder().display()
                    ),
                );
            }
        }
    }
    store
        .state
        .mark_reviewed(&name, scope, delivery.tools.clone());
    if scope == SavedSkillScope::Shared {
        let skill = store
            .state
            .kept
            .get_mut(&name)
            .expect("review kept the skill");
        for tool in &delivery.tools {
            skill.missed_tools.remove(tool);
        }
        for tool in setup.skill_tools_gone()? {
            // One never given the shared text, or keeping its own, is asked
            // when it returns.
            if previously_reviewed.contains(&tool) && !cleared_overrides.contains(&tool) {
                skill.shared_reviewed.insert(tool);
                skill.missed_tools.insert(tool);
            }
            if !delivery.report.message.ends_with('.') {
                delivery.report.message.push('.');
            }
            delivery.report.message.push_str(&format!(
                " {} was left out, its folder is gone.",
                tool.display_name()
            ));
        }
    }
    for holder in &holders {
        if let Some(variants) = store.state.kept.get_mut(&name) {
            variants.record_recipient(*holder);
        }
    }
    let files = delivery.changes();
    let blocked = delivery.report.blocked.clone();
    let preview = SkillDeliveryPreview {
        token: fingerprint(&(
            id,
            scope,
            &delivery.tools,
            &cleared_overrides,
            delivery.digest()?,
            &blocked,
        ))?,
        files,
        blocked_own_copy: blocked
            .iter()
            .filter(|path| setup.home.join(path).exists())
            .cloned()
            .collect(),
        blocked,
        cleared_overrides,
    };
    Ok(PreparedSkillReview {
        picked,
        proposal,
        scope,
        preview,
        delivery,
    })
}

/// Remember an answer that is about to write, in case it is cut off.
fn hold_review(state: &mut SkillState, approved: &PreparedSkillReview) {
    let id = &approved.proposal.id;
    if let Some(picked) = &approved.picked {
        state.proposals.insert(id.clone(), picked.clone());
    }
    state.review_holds.insert(
        approved.proposal.name.clone(),
        ReviewHold {
            proposal: id.clone(),
            scope: approved.scope,
        },
    );
}

pub(crate) fn accept_skill_review(
    setup: &Setup,
    mut store: SkillStore,
    approved: PreparedSkillReview,
    token: Option<&str>,
) -> Result<SaveSkillResult, ServerError> {
    if token != Some(&approved.preview.token) {
        return Err(conflict(anyhow::anyhow!(
            "The skill delivery changed or hasn't been previewed. Review it again before accepting."
        )));
    }
    if !approved.preview.blocked.is_empty() {
        return Err(conflict(anyhow::anyhow!(
            "Resolve the blocked paths and review this skill again."
        )));
    }
    let name = approved.proposal.name.clone();
    // Freeze the previous source across a partial apply, process exit, or
    // skill store save error. Keep the original draft for a fresh review.
    let mut checkpoint = SkillStore::open(&setup.data).map_err(failed_store)?;
    if checkpoint.seen != store.seen {
        return Err(conflict(anyhow::anyhow!(
            "The saved skill state changed. Review this proposal again."
        )));
    }
    hold_review(&mut checkpoint.state, &approved);
    store.seen = checkpoint.save().map_err(failed_store)?;
    // Publish the chosen source and remove its overrides only after the
    // complete reviewed batch succeeds.
    let delivery = setup
        .apply_skill_review(approved.delivery)
        .map_err(conflict)?;
    store.state.review_holds.remove(&name);
    store.save().map_err(failed_store)?;
    Ok(SaveSkillResult::Saved {
        outdated: false,
        name,
        delivery: Some(delivery),
        undo: None,
    })
}

async fn work_on_disk<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, ServerError> + Send + 'static,
) -> Result<Json<T>, ServerError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| failed_store(error.into()))?
        .map(Json)
}

fn refuse_installed_name(name: &str) -> Result<()> {
    super::with_sources_lock(|| {
        ensure!(
            skill_registry::read_record(&skill_registry::default_wenlan_root(), name).is_none(),
            "this name is already held by the registry. Choose a different name"
        );
        Ok(())
    })?
}

fn saved(name: String, unchanged: bool) -> SaveSkillResult {
    let delivery = match super::invoke_delivery() {
        Ok(mut report) => {
            if unchanged {
                report.message = SKILL_UNCHANGED.into();
            }
            report
        }
        Err(error) => RulesSyncReport {
            written: Vec::new(),
            blocked: Vec::new(),
            blocked_codes: Vec::new(),
            notice_codes: Vec::new(),
            kept_in_place: Vec::new(),
            proposals: Vec::new(),
            bring_in_undo_id: None,
            left_as_edited: Vec::new(),
            message: format!(
                "{} Run `wenlan rules status --sync` to retry delivery. {error:#}",
                if unchanged {
                    SKILL_UNCHANGED
                } else {
                    "The skill is saved."
                }
            ),
        },
    };
    saved_with_delivery(name, delivery)
}

fn saved_with_delivery(name: String, delivery: RulesSyncReport) -> SaveSkillResult {
    SaveSkillResult::Saved {
        outdated: false,
        name,
        delivery: Some(delivery),
        undo: None,
    }
}

fn with_undo(mut result: SaveSkillResult, by_card: Option<SkillUndo>) -> SaveSkillResult {
    if let SaveSkillResult::Saved { undo, .. } = &mut result {
        *undo = by_card;
    }
    result
}

/// Take back the skill save `code` names, as Undo on the Skills page does.
/// `None` when a later save of the skill joined it or it is gone.
pub(crate) fn undo_saved_skill(
    setup: &Setup,
    code: &str,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<Option<()>> {
    let Some(id) = sent::saved_as(&setup.data, code)? else {
        return Ok(None);
    };
    undo_sent_edit(setup, &id, render).map(|_| Some(()))
}

fn with_outdated(mut result: SaveSkillResult, outdated: bool) -> SaveSkillResult {
    match &mut result {
        SaveSkillResult::Saved {
            outdated: value, ..
        }
        | SaveSkillResult::Proposed {
            outdated: value, ..
        } => *value = outdated,
        _ => {}
    }
    result
}

fn validation(error: anyhow::Error) -> ServerError {
    ServerError::ValidationError(format!("{error:#}"))
}

fn conflict(error: anyhow::Error) -> ServerError {
    ServerError::Conflict(format!("{error:#}"))
}

fn failed_store(error: anyhow::Error) -> ServerError {
    if error.is::<UnsupportedRulesyncState>() {
        return ServerError::Conflict(UnsupportedRulesyncState.to_string());
    }
    // The rules lock is the first step, so a wait that ran out changed
    // nothing: say so instead of calling the store unavailable.
    if error.is::<crate::rulesync_routes::RulesBusy>() {
        return ServerError::Conflict(wenlan_types::personal_rules::refusal::RULES_BUSY.to_owned());
    }
    tracing::warn!(%error, "[skills] personal skill store unavailable");
    ServerError::Internal("the personal skill store is unavailable".into())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ManagedSkill<Content = Vec<u8>> {
    pub tool: SavedSkillTool,
    /// Package-relative leaf snapshots, including each file's mode.
    pub files: BTreeMap<PathBuf, Snapshot<Content>>,
    pub directories: BTreeMap<PathBuf, FileMode>,
}

impl ManagedSkill<Vec<u8>> {
    fn files(&self) -> SkillFiles {
        self.files
            .iter()
            .filter_map(|(path, snapshot)| match snapshot {
                Snapshot::File { bytes, .. } => Some((path.clone(), bytes.clone())),
                _ => None,
            })
            .collect()
    }

    fn modes(&self) -> SkillModes {
        SkillModes {
            files: self
                .files
                .iter()
                .filter_map(|(path, snapshot)| match snapshot {
                    Snapshot::File { mode, .. } => Some((path.clone(), *mode)),
                    _ => None,
                })
                .collect(),
            directories: self.directories.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
enum Candidate<Content = Vec<u8>> {
    Agent {
        agent: String,
        files: BTreeMap<PathBuf, Content>,
    },
    Tool {
        folder: PathBuf,
        snapshot: ManagedSkill<Content>,
        changes: Option<ToolSkillChanges<Content>>,
    },
    Delivery,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound(deserialize = "Content: Deserialize<'de>"))]
struct ToolSkillChanges<Content = Vec<u8>> {
    changed_paths: BTreeSet<PathBuf>,
    removed_paths: BTreeSet<PathBuf>,
    previous: BTreeMap<PathBuf, Content>,
    previous_modes: BTreeMap<PathBuf, FileMode>,
}

impl ToolSkillChanges<Vec<u8>> {
    fn between(before: &ManagedSkill, after: &ManagedSkill) -> Option<Self> {
        let changed_paths: BTreeSet<_> = after
            .files
            .iter()
            .filter(|(path, snapshot)| before.files.get(*path) != Some(*snapshot))
            .map(|(path, _)| path.clone())
            .collect();
        let removed_paths: BTreeSet<_> = before
            .files
            .keys()
            .filter(|path| !after.files.contains_key(*path))
            .cloned()
            .collect();
        let mut previous = BTreeMap::new();
        let mut previous_modes = BTreeMap::new();
        for path in &changed_paths {
            if let Some(Snapshot::File { bytes, mode }) = before.files.get(path) {
                previous.insert(path.clone(), bytes.clone());
                if matches!(&after.files[path], Snapshot::File { mode: next, .. } if mode != next) {
                    previous_modes.insert(path.clone(), *mode);
                }
            }
        }
        (!changed_paths.is_empty() || !removed_paths.is_empty()).then_some(Self {
            changed_paths,
            removed_paths,
            previous,
            previous_modes,
        })
    }

    fn permissions(&self, current: &ManagedSkill) -> Vec<SkillPermissionChange> {
        self.previous_modes
            .iter()
            .filter_map(|(path, before)| {
                let Snapshot::File { mode: after, .. } = current.files.get(path)? else {
                    return None;
                };
                Some(SkillPermissionChange {
                    path: path.to_string_lossy().into_owned(),
                    before: before.to_string(),
                    after: after.to_string(),
                })
            })
            .collect()
    }
}

/// The skills Wenlan holds, read at most once while one list is shown.
#[derive(Default)]
struct HeldSkills(std::cell::OnceCell<Option<HeldSkillFiles>>);

type HeldSkillFiles = BTreeMap<String, BTreeMap<PathBuf, Vec<u8>>>;

impl HeldSkills {
    fn get(&self) -> Option<&HeldSkillFiles> {
        self.0
            .get_or_init(crate::rulesync_registry::held_for_review)
            .as_ref()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Draft<Content = Vec<u8>> {
    name: String,
    scope: SavedSkillScope,
    base: String,
    source: Candidate<Content>,
    /// Set for a web app's suggestion. Left out of other drafts so their
    /// ids stay what they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    web: Option<WebDraft>,
    /// Set when other tools keep their own, different copy of this new
    /// skill: this draft is the newest copy, and its card asks once for all
    /// of them (UX-SKILL-53).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    twin: Option<twin::TwinInfo>,
    /// Other tools whose own copy holds exactly this change to a skill
    /// Wenlan holds: one card, and its answer covers them too (UX-SKILL-53).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    same: Vec<twin::TwinCopy>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WebDraft {
    /// The skill changed after the version the app read.
    base_changed: bool,
    /// The app's edit and the skill's newer lines touch the same lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    base_conflict: bool,
}

impl Draft {
    fn preview(&self, id: String) -> Result<SkillProposal> {
        let (origin, files, changes) = match &self.source {
            Candidate::Delivery => {
                let SavedSkillScope::Tool { tool } = self.scope else {
                    bail!("a saved skill delivery needs a tool");
                };
                (SkillProposalOrigin::Delivery { tool }, Vec::new(), None)
            }
            Candidate::Agent { agent, files } => (
                SkillProposalOrigin::Agent {
                    agent: agent.clone(),
                },
                skills::preview(&self.name, files)?,
                None,
            ),
            Candidate::Tool {
                snapshot, changes, ..
            } => {
                let full_files = snapshot.files();
                let (files, changes) = match changes {
                    Some(changes) => {
                        let preview = skills::preview_changes(
                            &self.name,
                            &full_files,
                            &changes.previous,
                            &changes.changed_paths,
                            &changes.removed_paths,
                        )?;
                        (
                            preview.files,
                            Some(SkillProposalChanges {
                                removed: changes
                                    .removed_paths
                                    .iter()
                                    .map(|path| {
                                        path.to_str()
                                            .context("a removed skill path is not UTF-8")
                                            .map(str::to_owned)
                                    })
                                    .collect::<Result<_>>()?,
                                oversized: preview.oversized,
                                permissions: changes.permissions(snapshot),
                            }),
                        )
                    }
                    None => (skills::preview(&self.name, &full_files)?, None),
                };
                (
                    SkillProposalOrigin::Tool {
                        tool: snapshot.tool,
                    },
                    files,
                    changes,
                )
            }
        };
        Ok(SkillProposal {
            id,
            name: self.name.clone(),
            scope: self.scope,
            origin,
            files,
            changes,
            base_changed: self.web.is_some_and(|web| web.base_changed),
            base_conflict: self.web.is_some_and(|web| web.base_conflict),
            reaches_tools: Vec::new(),
            also_saved_by: Vec::new(),
            other_versions: Vec::new(),
            from_web: self.web.is_some(),
            twin: None,
            hold: None,
            same_in: Vec::new(),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct SkillModes {
    pub files: BTreeMap<PathBuf, FileMode>,
    pub directories: BTreeMap<PathBuf, FileMode>,
}

impl SkillModes {
    fn is_empty(&self) -> bool {
        self.files.is_empty() && self.directories.is_empty()
    }
}

#[derive(Default)]
pub(crate) struct ApprovedSkills {
    pub files: BTreeMap<String, SkillFiles>,
    pub modes: BTreeMap<String, SkillModes>,
}

/// Saved sources protect existing receipts during sync. Their bytes are
/// available to the review planner only.
pub(crate) struct SavedSkillDeliveries {
    pub folders: BTreeMap<PathBuf, ManagedSkill>,
    pub names: BTreeMap<SavedSkillTool, BTreeSet<String>>,
    pub catch_up: BTreeMap<SavedSkillTool, ApprovedSkills>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Variants<Content = Vec<u8>> {
    shared: Option<BTreeMap<PathBuf, Content>>,
    tools: BTreeMap<SavedSkillTool, BTreeMap<PathBuf, Content>>,
    shared_modes: SkillModes,
    tool_modes: BTreeMap<SavedSkillTool, SkillModes>,
    // Recipients whose delivery of the current variant was reviewed.
    shared_reviewed: BTreeSet<SavedSkillTool>,
    /// Tools whose absent folders missed a shared delivery.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    missed_tools: BTreeSet<SavedSkillTool>,
    reviewed_tools: BTreeSet<SavedSkillTool>,
    /// The tool folder the person wrote this skill in and shared it from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    written_in: Option<PathBuf>,
    /// The AI tool whose save this text is; `None` when it is the person's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    saved_by: Option<String>,
    /// A restore took this copy back out of the tools.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    restored: bool,
    installed_at: i64,
    updated_at: i64,
}

impl<Content> Default for Variants<Content> {
    fn default() -> Self {
        Self {
            shared: None,
            tools: BTreeMap::new(),
            shared_modes: SkillModes::default(),
            tool_modes: BTreeMap::new(),
            shared_reviewed: BTreeSet::new(),
            missed_tools: BTreeSet::new(),
            reviewed_tools: BTreeSet::new(),
            written_in: None,
            saved_by: None,
            restored: false,
            installed_at: 0,
            updated_at: 0,
        }
    }
}

impl<Content> Variants<Content> {
    fn applies_to(&self, tool: SavedSkillTool) -> bool {
        self.shared.is_some() || self.tools.contains_key(&tool)
    }

    fn recipients(&mut self, tool: SavedSkillTool) -> &mut BTreeSet<SavedSkillTool> {
        if self.tools.contains_key(&tool) {
            &mut self.reviewed_tools
        } else {
            &mut self.shared_reviewed
        }
    }

    fn needs_delivery_review(&self, tool: SavedSkillTool) -> bool {
        if self.tools.contains_key(&tool) {
            !self.reviewed_tools.contains(&tool)
        } else {
            self.shared.is_some() && !self.shared_reviewed.contains(&tool)
        }
    }

    fn record_recipient(&mut self, tool: SavedSkillTool) {
        self.recipients(tool).insert(tool);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ReviewHold {
    proposal: String,
    scope: SavedSkillScope,
}

#[derive(Debug, Serialize, Deserialize)]
struct SkillState<Content = Vec<u8>> {
    proposals: BTreeMap<String, Draft<Content>>,
    kept: BTreeMap<String, Variants<Content>>,
    ignored: BTreeMap<PathBuf, String>,
    approved_local: BTreeMap<PathBuf, ManagedSkill<Content>>,
    review_holds: BTreeMap<String, ReviewHold>,
    /// Tool edits Wenlan sent on by itself, kept for Undo.
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    sent: Vec<sent::SentEdit<Content>>,
    /// Folders a removed skill was written in: the removal leaves them.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    released: BTreeSet<PathBuf>,
    /// Drafts of a new skill only its own tool has. It stays there and asks
    /// nothing; the draft is what "Use in all tools" shares.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    quiet: BTreeSet<String>,
    /// When an AI tool's waiting save arrived, and which other tools saved a
    /// different version of the same skill (UX-SKILL-50), by card id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    saved: BTreeMap<String, SavedNote>,
    /// A different version of a skill that another AI tool saved (or that a
    /// 0.23.0 stack held with no time), kept beside the one card the skill has
    /// so its only copy is never deleted. Leaving the card out brings the
    /// newest of them up (UX-SKILL-50).
    #[serde(default = "BTreeMap::new", skip_serializing_if = "BTreeMap::is_empty")]
    parked: BTreeMap<String, Draft<Content>>,
    /// Old suggestions set aside without an answer from the person.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    outdated: Vec<OutdatedSkill>,
    /// Content of unexpired set-aside suggestions, keyed by card id.
    #[serde(default = "BTreeMap::new", skip_serializing_if = "BTreeMap::is_empty")]
    outdated_drafts: BTreeMap<String, Draft<Content>>,
    /// AI tool saves Wenlan sent on by itself, kept for Undo (UX-SKILL-50).
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    flowed: Vec<sent::FlowedSave<Content>>,
    /// Changes of both lists that a newer one took the place of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    replaced: Vec<sent::ReplacedEdit>,
    /// Texts the person undid or left out: a save of one asks instead of
    /// flowing. Each is a short fingerprint, so the list is not capped; a
    /// skill's texts are forgotten when the skill is removed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    declined: Vec<DeclinedText>,
    /// Copies of one skill in different tools that the person chose to keep
    /// as they are, each a fingerprint of the texts: one of them changing
    /// asks again (UX-SKILL-53).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    kept_twins: BTreeSet<String>,
    /// When Wenlan saw that the person had deleted a copy by hand, in seconds
    /// since 1970, so it can be told once (UX-SKILL-46).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    removed_by_hand_at: BTreeMap<PathBuf, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DeclinedText {
    name: String,
    key: String,
    /// Seconds since 1970.
    at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct OutdatedSkill {
    id: String,
    name: String,
    agent: String,
    web: bool,
    /// Seconds since 1970, when Wenlan set the old suggestion aside.
    at: u64,
    /// Said to the AI tool with its next save of this skill.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    told: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SavedNote {
    /// Milliseconds since 1970, raised when needed so a later save is later.
    /// 0 for a save stored before the time was kept: it always asks.
    at: u64,
    /// The other versions parked beside this card, newest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    others: Vec<String>,
    /// This card came up from the parked versions after the card before it
    /// was left out: it always asks and is never sent on alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    from_parked: bool,
    /// An undone answer waits until the AI tool saves again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    reopened: bool,
}

impl<Content> Default for SkillState<Content> {
    fn default() -> Self {
        Self {
            proposals: BTreeMap::new(),
            kept: BTreeMap::new(),
            ignored: BTreeMap::new(),
            approved_local: BTreeMap::new(),
            review_holds: BTreeMap::new(),
            sent: Vec::new(),
            released: BTreeSet::new(),
            quiet: BTreeSet::new(),
            saved: BTreeMap::new(),
            parked: BTreeMap::new(),
            outdated: Vec::new(),
            outdated_drafts: BTreeMap::new(),
            flowed: Vec::new(),
            replaced: Vec::new(),
            declined: Vec::new(),
            kept_twins: BTreeSet::new(),
            removed_by_hand_at: BTreeMap::new(),
        }
    }
}

/// What makes two tools' copies the same change (UX-SKILL-53): the same
/// files added, changed and removed, from the same bytes to the same bytes,
/// and the same files allowed to run before and after, so a card never
/// covers a change or a run permission it does not show. Other file modes
/// are left out; one tool's folder often has its own.
fn same_change_key(
    name: &str,
    base: &str,
    snapshot: &ManagedSkill,
    changes: Option<&ToolSkillChanges>,
) -> Result<String> {
    let files = snapshot.files();
    let modes = snapshot.modes().files;
    let can_run = |path: &PathBuf| modes.get(path).is_some_and(|mode| mode.can_run());
    let runs_now: BTreeSet<&PathBuf> = modes.keys().filter(|path| can_run(path)).collect();
    // What each copy changed: for every changed file whose bytes or run
    // permission differ, what it was before (no bytes: it is new) and whether
    // it could run then; and what it removed. A file only one tool changed,
    // or added, keeps the copies apart.
    let changed = changes.map(|changes| {
        let mut changed: BTreeMap<&PathBuf, (Option<&Vec<u8>>, bool)> = BTreeMap::new();
        for path in &changes.changed_paths {
            let before = changes.previous.get(path);
            let ran = changes
                .previous_modes
                .get(path)
                .map_or_else(|| before.is_some() && can_run(path), |mode| mode.can_run());
            if before != files.get(path) || ran != can_run(path) {
                changed.insert(path, (before, ran));
            }
        }
        (changed, &changes.removed_paths)
    });
    fingerprint(&(name, base, &files, &runs_now, &changed))
}

impl SkillState<Vec<u8>> {
    /// True once: the next matching save or withdrawal can tell the AI tool
    /// whose suggestion for this skill was set aside.
    fn tell_outdated(&mut self, agent: &str, name: &str, web: bool) -> bool {
        let mut tell = false;
        for item in &mut self.outdated {
            if item.agent == agent && item.name == name && item.web == web && !item.told {
                item.told = true;
                tell = true;
            }
        }
        tell
    }

    /// An AI suggestion made from an older version of the saved skill can
    /// never be accepted, so it never waits: Wenlan sets it aside and keeps a
    /// note of it. Nobody declined it, so its text may be suggested again.
    fn set_aside_outdated(&mut self) -> Result<()> {
        let now = sent::now();
        self.outdated
            .retain(|item| now.saturating_sub(item.at) < sent::LISTED_FOR);
        self.flowed
            .retain(|item| item.answer.is_none() || now.saturating_sub(item.at) < sent::LISTED_FOR);
        self.outdated_drafts
            .retain(|id, _| self.outdated.iter().any(|item| &item.id == id));
        let mut old = Vec::new();
        for (id, draft) in self.proposals.iter().chain(&self.parked) {
            if let Candidate::Agent { agent, .. } = &draft.source {
                if !self.review_holds.contains_key(&draft.name)
                    && draft.base != self.revision(&draft.name)?
                {
                    old.push(OutdatedSkill {
                        id: id.clone(),
                        name: draft.name.clone(),
                        agent: agent.clone(),
                        web: draft.web.is_some(),
                        at: now,
                        told: false,
                    });
                }
            }
        }
        if old.is_empty() {
            return Ok(());
        }
        old.sort_by_key(|item| self.saved.get(&item.id).map_or(0, |note| note.at));
        for item in &old {
            if let Some(draft) = self
                .proposals
                .remove(&item.id)
                .or_else(|| self.parked.remove(&item.id))
            {
                self.outdated_drafts.insert(item.id.clone(), draft);
            }
            self.saved.remove(&item.id);
            self.quiet.remove(&item.id);
        }
        self.outdated.extend(old);
        self.collapse_agent_drafts();
        Ok(())
    }

    fn revision(&self, name: &str) -> Result<String> {
        fingerprint(&self.kept.get(name).map(|skill| {
            (
                &skill.shared,
                &skill.tools,
                &skill.shared_modes,
                &skill.tool_modes,
            )
        }))
    }

    /// Save the person's skill, or leave an identical one and its approved
    /// deliveries as they are. True when nothing changed.
    fn keep_person_save(&mut self, name: &str, scope: SavedSkillScope, files: SkillFiles) -> bool {
        let same = self.kept.get(name).is_some_and(|kept| match scope {
            SavedSkillScope::Shared => {
                kept.shared.as_ref() == Some(&files) && kept.tools.values().all(|own| *own == files)
            }
            SavedSkillScope::Tool { tool } => kept.tools.get(&tool) == Some(&files),
        });
        // A folder an earlier removal left alone is taken back by a save.
        let released = self
            .released
            .iter()
            .any(|folder| folder.file_name().is_some_and(|leaf| leaf == name));
        if same && !released {
            return true;
        }
        self.keep(name, scope, files, SkillModes::default());
        false
    }

    fn keep(&mut self, name: &str, scope: SavedSkillScope, files: SkillFiles, modes: SkillModes) {
        let now = chrono::Utc::now().timestamp();
        // A skill of this name is Wenlan's again: what it writes from here
        // on is a copy, also in a folder an earlier removal left alone.
        self.released
            .retain(|folder| folder.file_name().is_none_or(|leaf| leaf != name));
        let variants = self
            .kept
            .entry(name.to_owned())
            .or_insert_with(|| Variants {
                installed_at: now,
                ..Default::default()
            });
        variants.updated_at = now;
        variants.restored = false;
        // The text every tool gets is the one the lists show; one tool's own
        // copy says nothing about who wrote that.
        if scope == SavedSkillScope::Shared || variants.shared.is_none() {
            variants.saved_by = None;
        }
        match scope {
            SavedSkillScope::Shared => {
                variants.missed_tools.clear();
                variants.shared = Some(files);
                variants.shared_modes = modes;
                variants.tools.clear();
                variants.tool_modes.clear();
                variants.shared_reviewed.clear();
                variants.reviewed_tools.clear();
            }
            SavedSkillScope::Tool { tool } => {
                variants.tools.insert(tool, files);
                variants.reviewed_tools.remove(&tool);
                if modes.is_empty() {
                    variants.tool_modes.remove(&tool);
                } else {
                    variants.tool_modes.insert(tool, modes);
                }
            }
        }
    }

    /// The AI tool whose save the kept text of `name` is.
    fn saved_by(&self, name: &str) -> Option<String> {
        self.kept.get(name)?.saved_by.clone()
    }

    fn credit(&mut self, name: &str, saved_by: Option<String>) {
        if let Some(skill) = self.kept.get_mut(name) {
            skill.saved_by = saved_by;
        }
    }

    fn mark_reviewed(
        &mut self,
        name: &str,
        scope: SavedSkillScope,
        tools: BTreeSet<SavedSkillTool>,
    ) {
        let variants = self.kept.get_mut(name).expect("review kept the skill");
        match scope {
            SavedSkillScope::Shared => variants.shared_reviewed = tools,
            SavedSkillScope::Tool { tool } => variants.record_recipient(tool),
        }
    }

    fn queue_new_tool_deliveries(
        &mut self,
        home: &Path,
        enrolled: &BTreeSet<SavedSkillTool>,
        no_delivery: &BTreeSet<PathBuf>,
        blocked: &mut BTreeMap<PathBuf, (Code, String)>,
        deliveries: &mut BTreeMap<PathBuf, String>,
        unqueued: &mut BTreeSet<PathBuf>,
    ) -> Result<()> {
        // A tool that is back gets the text it missed by itself only as a
        // plain change. Any other is asked, like a tool never given the skill.
        let scanner = SkillHome::open(home)?;
        for (name, variants) in &mut self.kept {
            let Some(shared) = &variants.shared else {
                continue;
            };
            if self.review_holds.contains_key(name) {
                continue;
            }
            let asked: Vec<SavedSkillTool> = variants
                .missed_tools
                .iter()
                .copied()
                .filter(|&tool| {
                    !variants.tools.contains_key(&tool)
                        && catch_up_is_plain(
                            &scanner,
                            tool,
                            name,
                            shared,
                            Some(&variants.shared_modes),
                        ) == Some(false)
                })
                .collect();
            for tool in asked {
                variants.missed_tools.remove(&tool);
                variants.shared_reviewed.remove(&tool);
            }
        }
        for (name, variants) in &self.kept {
            if self.review_holds.contains_key(name) {
                continue;
            }
            for &tool in enrolled
                .iter()
                .filter(|&&tool| variants.needs_delivery_review(tool))
            {
                let target = rulesync_personal::PERSONAL_TARGETS
                    .iter()
                    .find(|target| target.tool == tool)
                    .context("unknown personal skill tool")?;
                let folder = Path::new(target.skills.destination).join(name);
                if std::fs::symlink_metadata(home.join(target.folder()))
                    .is_err_and(|error| error.kind() == ErrorKind::NotFound)
                {
                    continue;
                }
                if no_delivery.contains(&folder) {
                    continue;
                }
                if self.waiting() >= MAX_AGENT_PROPOSALS * 2 {
                    unqueued.insert(folder);
                    continue;
                }
                let draft = Draft {
                    name: name.clone(),
                    scope: SavedSkillScope::Tool { tool },
                    base: self.revision(name)?,
                    source: Candidate::Delivery,
                    web: None,
                    twin: None,
                    same: Vec::new(),
                };
                let id = fingerprint(&draft)?;
                self.proposals.entry(id.clone()).or_insert(draft);
                blocked.entry(folder.clone()).or_insert_with(|| {
                    deliveries.insert(folder, id);
                    (Code::ReviewNeeded, format!("A saved skill is ready to review for this tool. Run `{PENDING_SKILLS_COMMAND}`."))
                });
            }
        }
        Ok(())
    }

    /// File an AI tool's save. A skill has one waiting card: this save
    /// replaces the same tool's earlier ones, and another tool's different
    /// version is kept beside it (UX-SKILL-50).
    fn propose_agent(&mut self, draft: Draft) -> Result<SkillProposal> {
        // The person's interrupted review of this skill must be finished
        // first: a new save cannot take its place.
        ensure!(
            !self.review_holds.contains_key(&draft.name),
            "The person is in the middle of reviewing {}. Ask them to finish it in Wenlan's Skills page or `{PENDING_SKILLS_COMMAND}`, then save again.",
            draft.name
        );
        let id = fingerprint(&draft)?;
        // The saved skill is again as it was when this text was set aside.
        self.outdated.retain(|item| item.id != id);
        self.outdated_drafts.remove(&id);
        if let Some(parked) = self.parked.remove(&id) {
            self.proposals.insert(id.clone(), parked);
        }
        let proposal = match self.proposals.get(&id) {
            Some(current) => current.preview(id.clone())?,
            None => {
                ensure!(
                    self.proposals
                        .values()
                        .chain(self.parked.values())
                        .filter(|draft| matches!(draft.source, Candidate::Agent { .. }))
                        .count()
                        < MAX_AGENT_PROPOSALS,
                    "review some pending skill proposals before adding more"
                );
                let proposal = draft.preview(id.clone())?;
                self.proposals.insert(id.clone(), draft);
                proposal
            }
        };
        // The newest save is the later one, also within the same millisecond.
        let latest = self.saved.values().map(|note| note.at).max().unwrap_or(0);
        let now = u64::try_from(chrono::Utc::now().timestamp_millis()).unwrap_or(0);
        let note = self.saved.entry(id).or_default();
        note.at = now.max(latest + 1);
        note.from_parked = false;
        note.reopened = false;
        self.collapse_agent_drafts();
        Ok(proposal)
    }

    /// Take back the waiting suggestions `agent` made for the named skills:
    /// a local AI tool's saves (`web` false) or a web app's (`web` true),
    /// never the other kind, another tool's, a tool's own copy, or a skill
    /// whose review the person left half done. Another tool's version parked
    /// beside a withdrawn card becomes the card. Returns the names that had
    /// one.
    fn withdraw_agent(&mut self, agent: &str, web: bool, names: &[String]) -> Vec<String> {
        let held: BTreeSet<String> = self
            .review_holds
            .values()
            .map(|hold| hold.proposal.clone())
            .collect();
        let ids: Vec<(String, String)> = self
            .proposals
            .iter()
            .chain(self.parked.iter())
            .filter(|(id, draft)| {
                names.contains(&draft.name)
                    && draft.web.is_some() == web
                    && !held.contains(*id)
                    && !self.review_holds.contains_key(&draft.name)
                    && matches!(&draft.source, Candidate::Agent { agent: by, .. } if by == agent)
            })
            .map(|(id, draft)| (id.clone(), draft.name.clone()))
            .collect();
        let mut withdrawn: Vec<String> = Vec::new();
        for (id, name) in ids {
            self.proposals.remove(&id);
            self.parked.remove(&id);
            self.saved.remove(&id);
            self.quiet.remove(&id);
            if !withdrawn.contains(&name) {
                withdrawn.push(name);
            }
        }
        if !withdrawn.is_empty() {
            self.collapse_agent_drafts();
        }
        withdrawn
    }

    /// An AI tool's save of a new name whose SKILL.md body reads exactly as
    /// one already waiting or held under another name: nothing is added and
    /// the AI tool is told that name.
    fn same_skill_elsewhere(&self, name: &str, files: &SkillFiles) -> Option<SaveSkillResult> {
        // A save of a name already here is an edit or a resend of that skill.
        if self.kept.contains_key(name) || self.proposals.values().any(|draft| draft.name == name) {
            return None;
        }
        let body = skill_md_body(files)?;
        // The same skill: the same SKILL.md text (its name and description in
        // the header may differ) and the same files beside it.
        fn rest(files: &SkillFiles) -> Vec<(&PathBuf, &Vec<u8>)> {
            files
                .iter()
                .filter(|(path, _)| path.as_path() != Path::new("SKILL.md"))
                .collect()
        }
        let same =
            |other: &SkillFiles| skill_md_body(other) == Some(body) && rest(other) == rest(files);
        let (other, message) = if let Some(draft) = self.proposals.iter().find_map(|(id, draft)| {
            let other = match &draft.source {
                Candidate::Agent { files, .. } => files.clone(),
                Candidate::Tool { snapshot, .. } => snapshot.files(),
                Candidate::Delivery => return None,
            };
            (!self.quiet.contains(id) && same(&other)).then_some(draft)
        }) {
            (
                draft.name.clone(),
                format!(
                    "The same skill is already waiting for the person as `{}`; nothing new was added.",
                    draft.name
                ),
            )
        } else {
            let (other, _) = self.kept.iter().find(|(_, variants)| {
                variants
                    .shared
                    .iter()
                    .chain(variants.tools.values())
                    .any(same)
            })?;
            (
                other.clone(),
                format!("You already have this skill as `{other}`; nothing new was added."),
            )
        };
        Some(saved_with_delivery(
            other,
            RulesSyncReport {
                written: Vec::new(),
                blocked: Vec::new(),
                blocked_codes: Vec::new(),
                notice_codes: Vec::new(),
                kept_in_place: Vec::new(),
                proposals: Vec::new(),
                bring_in_undo_id: None,
                left_as_edited: Vec::new(),
                message,
            },
        ))
    }

    /// One waiting card for each skill and scope an AI tool saved. Among
    /// saves with a time the newest is the card; the same tool's older saves
    /// are dropped, and another tool's different version is parked beside the
    /// card, never deleted. Saves with no time (stored by 0.23.0) cannot be
    /// ordered: one is the card, every other distinct text is parked, and the
    /// card always asks. A held proposal (an interrupted review), a web app's
    /// suggestion and a quiet draft are left as they are.
    fn collapse_agent_drafts(&mut self) {
        let held: BTreeSet<String> = self
            .review_holds
            .values()
            .map(|hold| hold.proposal.clone())
            .collect();
        let agent_files = |draft: &Draft| match &draft.source {
            Candidate::Agent { agent, files } if draft.web.is_none() => {
                Some((agent.clone(), files.clone()))
            }
            _ => None,
        };
        // Every movable save, by skill and scope.
        let mut groups: Vec<(String, SavedSkillScope, Vec<String>)> = Vec::new();
        for (id, draft) in self.proposals.iter().chain(self.parked.iter()) {
            // A skill under an interrupted review is left whole: the held
            // card is not touched, and nothing is brought up beside it.
            if held.contains(id)
                || self.review_holds.contains_key(&draft.name)
                || self.quiet.contains(id)
                || agent_files(draft).is_none()
            {
                continue;
            }
            match groups
                .iter_mut()
                .find(|(name, scope, _)| *name == draft.name && *scope == draft.scope)
            {
                Some((_, _, ids)) => ids.push(id.clone()),
                None => groups.push((draft.name.clone(), draft.scope, vec![id.clone()])),
            }
        }
        for (_, _, ids) in groups {
            let mut saves: Vec<(u64, String, String, SkillFiles)> = ids
                .into_iter()
                .filter_map(|id| {
                    let draft = self.proposals.get(&id).or_else(|| self.parked.get(&id))?;
                    let (agent, files) = agent_files(draft)?;
                    let at = self.saved.get(&id).map_or(0, |note| note.at);
                    Some((at, id, agent, files))
                })
                .collect();
            // Oldest first; the newest is last.
            saves.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
            let Some((card_at, card, card_agent, card_files)) = saves.pop() else {
                continue;
            };
            let mut keep: Vec<(u64, String, SkillFiles)> = Vec::new();
            let mut dropped: Vec<String> = Vec::new();
            if card_at > 0 {
                let mut by_agent: BTreeMap<String, Vec<(u64, String, SkillFiles)>> =
                    BTreeMap::new();
                for (at, id, agent, files) in saves {
                    if agent == card_agent || files == card_files {
                        dropped.push(id);
                    } else {
                        by_agent.entry(agent).or_default().push((at, id, files));
                    }
                }
                for (_, versions) in by_agent {
                    // Saves with a time are newer than any without one.
                    if versions.iter().any(|(at, ..)| *at > 0) {
                        let newest = versions.len() - 1;
                        for (index, (at, id, files)) in versions.into_iter().enumerate() {
                            if index == newest && at > 0 {
                                keep.push((at, id, files));
                            } else {
                                dropped.push(id);
                            }
                        }
                    } else {
                        keep.extend(versions);
                    }
                }
            } else {
                // Nothing here has a time: keep one of each distinct text.
                let mut seen = vec![card_files.clone()];
                for (at, id, _, files) in saves {
                    if seen.contains(&files) {
                        dropped.push(id);
                    } else {
                        seen.push(files.clone());
                        keep.push((at, id, files));
                    }
                }
            }
            keep.sort_by(|a, b| (b.0, &b.1).cmp(&(a.0, &a.1)));
            // A tool's copy folded beside any save of this skill stays beside
            // the card that remains, also when a newer save replaced its card.
            let group: Vec<&String> = std::iter::once(&card)
                .chain(&dropped)
                .chain(keep.iter().map(|(_, id, _)| id))
                .collect();
            let mut copies: Vec<String> = Vec::new();
            for id in group {
                for other in self.saved.get(id).into_iter().flat_map(|note| &note.others) {
                    let is_copy = self
                        .parked
                        .get(other)
                        .is_some_and(|draft| matches!(draft.source, Candidate::Tool { .. }));
                    if is_copy && !copies.contains(other) {
                        copies.push(other.clone());
                    }
                }
            }
            for id in &dropped {
                self.proposals.remove(id);
                self.parked.remove(id);
                self.saved.remove(id);
            }
            if let Some(draft) = self.parked.remove(&card) {
                self.proposals.insert(card.clone(), draft);
                self.saved.entry(card.clone()).or_default().from_parked = true;
            }
            for (_, id, _) in &keep {
                if let Some(draft) = self.proposals.remove(id) {
                    self.parked.insert(id.clone(), draft);
                }
            }
            let note = self.saved.entry(card).or_default();
            note.others = keep
                .into_iter()
                .map(|(_, id, _)| id)
                .chain(copies)
                .collect();
        }
        let (proposals, parked) = (&self.proposals, &self.parked);
        self.saved
            .retain(|id, _| proposals.contains_key(id) || parked.contains_key(id));
        for note in self.saved.values_mut() {
            note.others.retain(|id| parked.contains_key(id));
        }
    }

    /// A tool's copy parked beside an AI save is read again on every scan.
    fn forget_parked_tool_copies(&mut self) {
        self.parked
            .retain(|_, draft| matches!(draft.source, Candidate::Agent { .. }));
        for note in self.saved.values_mut() {
            let parked = &self.parked;
            note.others.retain(|id| parked.contains_key(id));
        }
    }

    /// A tool's own, different copy of a skill Wenlan holds is not a new skill:
    /// when an AI tool also saved a version, both are one card for the skill,
    /// the copy listed beside the save (UX-SKILL-53).
    fn fold_held_copies(&mut self, held: &BTreeSet<String>) {
        let copies: Vec<String> = self
            .proposals
            .iter()
            .filter(|(id, draft)| {
                matches!(draft.source, Candidate::Tool { .. })
                    && draft.twin.is_none()
                    && !self.quiet.contains(*id)
                    && (self.kept.contains_key(&draft.name) || held.contains(&draft.name))
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in copies {
            let Some(name) = self.proposals.get(&id).map(|draft| draft.name.clone()) else {
                continue;
            };
            if self.review_holds.contains_key(&name) {
                continue;
            }
            // The skill's card: its newest AI save.
            let card = self
                .proposals
                .iter()
                .filter(|(card, draft)| {
                    draft.name == name
                        && draft.web.is_none()
                        && matches!(draft.source, Candidate::Agent { .. })
                        && self.saved.contains_key(*card)
                })
                .max_by_key(|(card, _)| self.saved.get(*card).map_or(0, |note| note.at))
                .map(|(card, _)| card.clone());
            let Some(card) = card else { continue };
            if let Some(draft) = self.proposals.remove(&id) {
                self.parked.insert(id.clone(), draft);
                self.saved.entry(card).or_default().others.push(id);
            }
        }
    }

    /// Two tools whose own copies of a skill Wenlan holds carry exactly the
    /// same change are one card: the first tool's draft asks, the others ride
    /// on it, and its answer covers them all (UX-SKILL-53).
    fn fold_same_tool_changes(
        &mut self,
        held: &BTreeSet<String>,
        covered: &mut BTreeSet<PathBuf>,
    ) -> Result<()> {
        let mut groups: BTreeMap<String, Vec<(SavedSkillTool, String)>> = BTreeMap::new();
        for (id, draft) in &self.proposals {
            let Candidate::Tool {
                snapshot, changes, ..
            } = &draft.source
            else {
                continue;
            };
            if draft.twin.is_some()
                || self.quiet.contains(id)
                || self.review_holds.contains_key(&draft.name)
                || !(changes.is_some()
                    || self.kept.contains_key(&draft.name)
                    || held.contains(&draft.name))
            {
                continue;
            }
            let key = same_change_key(&draft.name, &draft.base, snapshot, changes.as_ref())?;
            groups
                .entry(key)
                .or_default()
                .push((snapshot.tool, id.clone()));
        }
        for (_, mut ids) in groups {
            if ids.len() < 2 {
                continue;
            }
            ids.sort();
            let (_, card) = ids.remove(0);
            let mut same = Vec::new();
            for (_, id) in ids {
                let Some(draft) = self.proposals.remove(&id) else {
                    continue;
                };
                if let Candidate::Tool {
                    folder, snapshot, ..
                } = draft.source
                {
                    // The report gives one reason for the one card.
                    covered.insert(folder.clone());
                    same.push(twin::TwinCopy {
                        tool: snapshot.tool,
                        hash: fingerprint(&snapshot)?,
                        folder,
                        differs: false,
                    });
                }
                same.extend(draft.same);
            }
            if let Some(draft) = self.proposals.get_mut(&card) {
                for copy in same {
                    if !draft.same.iter().any(|old| old.folder == copy.folder) {
                        draft.same.push(copy);
                    }
                }
            }
        }
        Ok(())
    }

    /// This card is the newest of several AI tools' versions, and each of
    /// them has a save time, so newest wins (product intent: copies that
    /// differ, the newest wins, told after with Undo).
    pub(crate) fn saved_newest_with_times(&self, id: &str) -> bool {
        self.saved.get(id).is_some_and(|note| {
            note.at > 0
                && !note.from_parked
                && note.others.iter().all(|other| {
                    self.saved
                        .get(other)
                        .is_some_and(|older| older.at > 0 && older.at < note.at)
                })
        })
    }

    /// Whether this card is one an AI tool saved with a time and no other
    /// version waits: it may go on without a question.
    fn saved_alone_with_a_time(&self, id: &str) -> bool {
        self.saved
            .get(id)
            .is_some_and(|note| note.at > 0 && note.others.is_empty() && !note.from_parked)
    }

    /// How many proposals wait for an answer: quiet drafts ask nothing.
    fn waiting(&self) -> usize {
        self.proposals
            .keys()
            .filter(|id| !self.quiet.contains(*id))
            .count()
    }

    /// Whether the saved skill is neither what the AI tool read (`read`) nor
    /// what it sends, so its save would take out a change it never saw.
    fn changed_since(&self, read: &str, name: &str, sent: &SkillFiles) -> bool {
        use crate::rulesync_routes::files_version;
        let Some(kept) = self.kept.get(name) else {
            return false;
        };
        let now: Vec<String> = kept
            .shared
            .iter()
            .chain(kept.tools.values())
            .map(files_version)
            .collect();
        !now.is_empty()
            && !now
                .iter()
                .any(|now| now == read || *now == files_version(sent))
    }

    /// A card as the person sees it. A web app's card also shows what it
    /// changes against the saved skill and which tools accepting it reaches.
    fn show(
        &self,
        setup: &Setup,
        id: &str,
        draft: &Draft,
        enrolled: &BTreeSet<&str>,
        held: &HeldSkills,
    ) -> Result<SkillProposal> {
        let mut proposal = self.show_one(setup, id, draft, enrolled, held)?;
        twin::show(&setup.home, draft, &mut proposal);
        // A cut-off answer can only be finished: there is no other text to pick.
        if let (Some(twin), true) = (
            &mut proposal.twin,
            self.review_holds.contains_key(&draft.name),
        ) {
            twin.wordings.clear();
        }
        // Another tool's different version waits beside the card: shown as a
        // change of its own, so the person can see it (UX-SKILL-50).
        for other in self.saved.get(id).map_or(&[][..], |note| &note.others) {
            if let Some(other_draft) = self.parked.get(other) {
                let version = self.show_one(setup, other, other_draft, enrolled, held)?;
                if let SkillProposalOrigin::Agent { agent } = &version.origin {
                    proposal.also_saved_by.push(agent.clone());
                }
                proposal.other_versions.push(version);
            }
        }
        Ok(proposal)
    }

    fn show_one(
        &self,
        setup: &Setup,
        id: &str,
        draft: &Draft,
        enrolled: &BTreeSet<&str>,
        held_skills: &HeldSkills,
    ) -> Result<SkillProposal> {
        let mut proposal = draft.preview(id.to_owned())?;
        proposal.same_in = draft.same.iter().map(|copy| copy.tool).collect();
        let held_by_name = matches!(draft.source, Candidate::Tool { changes: None, .. })
            && (held_skills
                .get()
                .is_some_and(|held| held.contains_key(&draft.name))
                || setup
                    .adopted_skill_source(&draft.name)
                    .ok()
                    .flatten()
                    .is_some());
        let copy;
        let (files, from_tool) = match &draft.source {
            Candidate::Agent { files, .. } => (files, false),
            // A tool's own copy of a skill Wenlan holds shows what it
            // changes against the held one, not as a new skill.
            Candidate::Tool {
                snapshot,
                changes: None,
                ..
            } if self.kept.contains_key(&draft.name) || held_by_name => {
                copy = snapshot.files();
                (&copy, true)
            }
            // A tool's edit of a copy Wenlan delivered shows what the tool changed.
            Candidate::Tool {
                changes: Some(changes),
                ..
            } => {
                for file in &mut proposal.files {
                    let old = changes
                        .previous
                        .get(Path::new(&file.path))
                        .and_then(|bytes| std::str::from_utf8(bytes).ok());
                    if let (Some(old), Some(new)) = (old, file.text.as_deref()) {
                        let diff =
                            rulesync_personal::describe_personal_file_change(&file.path, old, new);
                        file.diff =
                            Some(skill_registry::printable(&diff).replace('\t', "<U+0009>"));
                    }
                }
                proposal.hold = sent::delivery_hold(id);
                return Ok(proposal);
            }
            _ => return Ok(proposal),
        };
        // A change to a skill Wenlan holds shows only what it changes, also
        // when an AI tool on this computer saved it (UX-SKILL-50).
        if from_tool {
            // No reason of its own: the card it sits on gives the reasons.
        } else if draft.web.is_some() {
            proposal.reaches_tools = rulesync_personal::PERSONAL_TARGETS
                .iter()
                .filter(|target| enrolled.contains(target.id))
                .filter(|target| match draft.scope {
                    SavedSkillScope::Shared => true,
                    SavedSkillScope::Tool { tool } => tool == target.tool,
                })
                .map(|target| target.id.to_owned())
                .collect();
        }
        // A check that cannot be read shows no reason; the send refuses it.
        if !from_tool {
            proposal.hold = sent::waiting_hold(setup, self, id, draft, files)
                .unwrap_or(None)
                .or_else(|| sent::delivery_hold(id));
        } else {
            proposal.hold = sent::delivery_hold(id);
        }
        let held;
        let current = self
            .kept
            .get(&draft.name)
            .and_then(|variants| match draft.scope {
                SavedSkillScope::Shared => variants.shared.as_ref(),
                SavedSkillScope::Tool { tool } => variants
                    .tools
                    .get(&tool)
                    .or_else(|| from_tool.then_some(variants.shared.as_ref()).flatten()),
            });
        // A tool's copy is compared with the skill Wenlan holds, wherever it
        // holds it: saved here, taken in from the tools, or stored.
        let current = match current {
            Some(current) => Some(current),
            None if from_tool => {
                held = held_skills
                    .get()
                    .and_then(|held| held.get(&draft.name).cloned())
                    .filter(|files| !files.is_empty())
                    .or_else(|| setup.adopted_skill_source(&draft.name).ok().flatten());
                held.as_ref()
            }
            None => None,
        };
        let Some(current) = current else {
            return Ok(proposal);
        };
        proposal
            .files
            .retain(|file| files.get(Path::new(&file.path)) != current.get(Path::new(&file.path)));
        for file in &mut proposal.files {
            let before = current
                .get(Path::new(&file.path))
                .and_then(|bytes| std::str::from_utf8(bytes).ok());
            let after = files
                .get(Path::new(&file.path))
                .and_then(|bytes| std::str::from_utf8(bytes).ok());
            if let (Some(before), Some(after)) = (before, after) {
                let diff =
                    rulesync_personal::describe_personal_file_change(&file.path, before, after);
                file.diff = Some(skill_registry::printable(&diff).replace('\t', "<U+0009>"));
            }
        }
        proposal.changes = Some(SkillProposalChanges {
            removed: current
                .keys()
                .filter(|path| !files.contains_key(*path))
                .map(|path| path.to_string_lossy().into_owned())
                .collect(),
            oversized: Vec::new(),
            permissions: Vec::new(),
        });
        Ok(proposal)
    }

    fn review(
        &mut self,
        home: &Path,
        id: String,
        action: SkillReviewAction,
        scope: Option<SavedSkillScope>,
        check_name: impl FnOnce(&str) -> Result<()>,
    ) -> Result<String> {
        let draft = self
            .proposals
            .get(&id)
            .context("this skill proposal is no longer current")?;
        let name = draft.name.clone();
        let interrupted = self.review_holds.get(&name);
        if let Some(hold) = interrupted {
            ensure!(
                hold.proposal == id && action == SkillReviewAction::Accept,
                "Finish the interrupted skill review first, or run `wenlan rules restore` to undo the setup."
            );
        }
        if action == SkillReviewAction::Dismiss {
            if let Candidate::Tool {
                folder, snapshot, ..
            } = &draft.source
            {
                // Keeping each tool's own is remembered for the copies together.
                if !draft
                    .twin
                    .as_ref()
                    .is_some_and(|twin| twin.asks || twin.one_edit)
                {
                    self.ignored.insert(folder.clone(), fingerprint(snapshot)?);
                }
            }
            // The same change in the other tools is left out with it.
            for copy in &draft.same {
                self.ignored.insert(copy.folder.clone(), copy.hash.clone());
            }
            // Keeping each tool's own: it asks again only if a copy changes.
            if let Some(twin) = &draft.twin {
                self.kept_twins.insert(twin.key.clone());
                self.kept_twins.insert(twin::keeps_own_key(&name)?);
            }
            if let (Candidate::Delivery, SavedSkillScope::Tool { tool }) =
                (&draft.source, draft.scope)
            {
                if let Some(skill) = self.kept.get_mut(&name) {
                    skill.missed_tools.remove(&tool);
                }
                if draft.base == self.revision(&name)? {
                    if let Some(skill) = self.kept.get_mut(&name) {
                        skill.record_recipient(tool);
                    }
                }
            }
            // Leaving an AI tool's card out remembers its text: the same text
            // saved again asks instead of going on by itself.
            if let Candidate::Agent { files, .. } = &draft.source {
                if draft.web.is_none() {
                    let key = sent::text_key(&name, files)?;
                    if !self
                        .declined
                        .iter()
                        .any(|old| old.name == name && old.key == key)
                    {
                        self.declined.push(DeclinedText {
                            name: name.clone(),
                            key,
                            at: sent::now(),
                        });
                    }
                }
            }
            self.proposals.remove(&id);
            return Ok(name);
        }
        ensure!(
            draft.base == self.revision(&name)?,
            "the saved skill changed after this proposal. Review a current proposal"
        );
        let scope = scope.unwrap_or(draft.scope);
        if let Some(hold) = interrupted {
            ensure!(
                scope == hold.scope,
                "Review the interrupted delivery with its original scope"
            );
        }
        let mut written_in = None;
        // Each tool keeps the file and folder modes of its own copy.
        let mut same_modes: BTreeMap<SavedSkillTool, SkillModes> = BTreeMap::new();
        let (files, modes) = match &draft.source {
            Candidate::Delivery => {
                ensure!(
                    scope == draft.scope,
                    "Review this delivery for its named tool"
                );
                self.proposals.remove(&id);
                return Ok(name);
            }
            Candidate::Agent { files, .. } => {
                check_name(&name)?;
                skills::preview(&name, files)?;
                (files.clone(), SkillModes::default())
            }
            Candidate::Tool {
                folder,
                snapshot,
                changes,
            } => {
                // Each refusal names a step that works (`wenlan skills
                // review` sends no scope without --tool or --shared).
                if draft.twin.is_some() {
                    ensure!(
                        scope == draft.scope,
                        "This skill is in more than one AI tool with different text, so it is reviewed only for the tools that hold it. Run `wenlan skills review {id} accept` with no --shared or --tool to use the newer copy in each tool that has it, with --tool and a tool that has it to use that one's, or `wenlan skills review {id} dismiss` to keep each tool's own."
                    );
                } else {
                    ensure!(
                        matches!(scope, SavedSkillScope::Shared) || scope == draft.scope,
                        "This skill came from another AI tool. Run `wenlan skills review {id} accept` without --tool to keep it there, or with --shared to use it in all AI tools."
                    );
                }
                if interrupted.is_none() {
                    // The other tools' copies hold this same change: taken with it.
                    for (copy_folder, copy) in twin::unchanged_same(home, &draft.same)? {
                        same_modes.insert(copy.tool, copy.modes());
                        self.ignored.remove(&copy_folder);
                        self.released.remove(&copy_folder);
                        self.approved_local.insert(copy_folder, copy);
                    }
                }
                if let (Some(twin), None) = (&draft.twin, interrupted) {
                    // The person chose to replace these copies with the newer one.
                    self.kept_twins.remove(&twin::keeps_own_key(&name)?);
                    for (copy_folder, copy) in twin::unchanged_copies(home, twin)? {
                        // Its text changes, not who may read or open it.
                        let (mut modes, own) = (snapshot.modes(), copy.modes());
                        let files = modes.files.iter_mut().map(|at| (at, &own.files));
                        let folders = modes.directories.iter_mut();
                        for ((path, mode), own) in
                            files.chain(folders.map(|at| (at, &own.directories)))
                        {
                            *mode = own.get(path).copied().unwrap_or(*mode);
                        }
                        same_modes.insert(copy.tool, modes);
                        self.ignored.remove(&copy_folder);
                        self.released.remove(&copy_folder);
                        self.approved_local.insert(copy_folder, copy);
                    }
                }
                if let (Some(twin), Some(_)) = (&draft.twin, interrupted) {
                    // Finish what was cut off: a copy is still as the person
                    // saw it, or already has the text they picked.
                    for (copy_folder, copy) in twin::unfinished_copies(home, twin, snapshot)? {
                        self.ignored.remove(&copy_folder);
                        self.released.remove(&copy_folder);
                        self.approved_local.insert(copy_folder, copy);
                    }
                }
                if interrupted.is_none() {
                    let scanning_root = SkillHome::open(home)?;
                    let current = scanning_root.package(folder, snapshot.tool)?;
                    ensure!(
                        current.as_ref().is_some_and(|current| snapshot == current),
                        "the tool edited this skill again. Run `wenlan rules status --sync` to review the current files"
                    );
                }
                self.approved_local.insert(folder.clone(), snapshot.clone());
                self.ignored.remove(folder);
                self.released.remove(folder);
                if changes.is_none() && scope == SavedSkillScope::Shared {
                    written_in = Some(folder.clone());
                }
                let files = snapshot.files();
                match changes {
                    Some(changes) => {
                        skills::preview_changes(
                            &name,
                            &files,
                            &changes.previous,
                            &changes.changed_paths,
                            &changes.removed_paths,
                        )?;
                    }
                    None => {
                        skills::preview(&name, &files)?;
                    }
                }
                (files, snapshot.modes())
            }
        };
        if let SavedSkillScope::Tool { tool } = scope {
            // The tools that hold their own copy take the newer one too; no
            // other tool is given the skill.
            let mut others = self
                .proposals
                .get(&id)
                .and_then(|draft| draft.twin.as_ref())
                .map(|twin| twin.holders(tool))
                .unwrap_or_default();
            others.extend(
                self.proposals
                    .get(&id)
                    .into_iter()
                    .flat_map(|draft| draft.same.iter().map(|copy| copy.tool)),
            );
            for other in others.into_iter().filter(|&other| other != tool) {
                let modes = same_modes.get(&other).unwrap_or(&modes).clone();
                self.keep(
                    &name,
                    SavedSkillScope::Tool { tool: other },
                    files.clone(),
                    modes,
                );
            }
        }
        // Two tools changed a skill every tool is given: the newer copy is
        // the one text again, for the tools already asked about it.
        let shared_again = self
            .proposals
            .get(&id)
            .is_some_and(|draft| draft.twin.is_some())
            .then(|| self.kept.get(&name))
            .flatten()
            .filter(|skill| skill.shared.is_some())
            .map(|skill| skill.shared_reviewed.clone());
        if let Some(asked) = shared_again {
            self.keep(&name, SavedSkillScope::Shared, files, modes);
            if let Some(skill) = self.kept.get_mut(&name) {
                skill.shared_reviewed = asked;
            }
        } else {
            self.keep(&name, scope, files, modes);
        }
        if let (Some(folder), Some(skill)) = (written_in, self.kept.get_mut(&name)) {
            skill.written_in = Some(folder);
        }
        let draft = self.proposals.remove(&id);
        let listed = scope == SavedSkillScope::Shared
            || self
                .kept
                .get(&name)
                .is_some_and(|skill| skill.shared.is_none());
        if let (Some(Candidate::Agent { agent, .. }), true) =
            (draft.map(|draft| draft.source), listed)
        {
            // The terminal's own name says neither which tool it was nor that
            // it was the person.
            self.credit(&name, Some(agent).filter(|agent| agent != "wenlan-cli"));
        }
        // Other versions were drafted on the skill as it was: they go.
        self.parked.retain(|_, draft| draft.name != name);
        let parked = &self.parked;
        self.saved
            .retain(|id, _| parked.contains_key(id) || self.proposals.contains_key(id));
        for note in self.saved.values_mut() {
            note.others.retain(|id| parked.contains_key(id));
        }
        Ok(name)
    }

    fn sources_matching(&self, tool: SavedSkillTool, only: Option<&str>) -> ApprovedSkills {
        let mut sources = ApprovedSkills::default();
        for (name, skill) in self
            .kept
            .iter()
            .filter(|(name, _)| only.is_none_or(|only| *name == only))
        {
            let (files, modes) = match (skill.tools.get(&tool), &skill.shared) {
                (Some(files), _) => (files, skill.tool_modes.get(&tool)),
                (None, Some(files)) => (files, Some(&skill.shared_modes)),
                (None, None) => continue,
            };
            sources.files.insert(name.clone(), files.clone());
            if let Some(modes) = modes.filter(|modes| !modes.is_empty()) {
                sources.modes.insert(name.clone(), modes.clone());
            }
        }
        sources
    }

    fn rows(&self) -> Result<Vec<InstalledSkillRow>> {
        self.kept
            .iter()
            .map(|(name, variants)| {
                let description = variants
                    .shared
                    .as_ref()
                    .or_else(|| variants.tools.values().next())
                    .and_then(|files| files.get(Path::new("SKILL.md")))
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .and_then(|markup| skill_registry::front_matter_field(markup, "description"));
                Ok(InstalledSkillRow {
                    skill: InstalledSkill {
                        name: name.clone(),
                        source: skill_registry::LOCAL_SOURCE.into(),
                        skill_id: name.clone(),
                        repo_path: String::new(),
                        commit: String::new(),
                        hash: self.revision(name)?,
                        verdict: Verdict::Warn,
                        scope: Scope::All,
                        description,
                        installed_at: variants.installed_at,
                        updated_at: variants.updated_at,
                    },
                    additions: String::new(),
                })
            })
            .collect()
    }

    fn clear_delivery_state(&mut self) {
        self.review_holds.clear();
        self.approved_local.clear();
        self.sent.clear();
        self.flowed.clear();
        self.replaced.clear();
        self.released.clear();
        self.proposals
            .retain(|_, draft| matches!(draft.source, Candidate::Agent { .. }));
        for skill in self.kept.values_mut() {
            skill.missed_tools.clear();
            skill.written_in = None;
            skill.restored = true;
            skill.shared_reviewed.clear();
            skill.reviewed_tools.clear();
        }
    }

    fn remove_kept(&mut self, name: &str) -> Result<bool> {
        ensure!(
            !self.review_holds.contains_key(name),
            "Finish the interrupted skill review before removing this skill."
        );
        let Some(removed) = self.kept.remove(name) else {
            return Ok(false);
        };
        self.flowed.retain(|old| old.name != name);
        self.replaced.retain(|old| old.name != name);
        self.released.extend(removed.written_in);
        let origins: Vec<_> = self
            .approved_local
            .keys()
            .filter(|path| path.file_name().is_some_and(|leaf| leaf == name))
            .cloned()
            .collect();
        for folder in origins {
            if let Some(snapshot) = self.approved_local.remove(&folder) {
                self.ignored.insert(folder, fingerprint(&snapshot)?);
            }
        }
        self.proposals.retain(|_, draft| draft.name != name);
        self.parked.retain(|_, draft| draft.name != name);
        self.declined.retain(|old| old.name != name);
        Ok(true)
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
struct SkillBlobHash(String);

impl SkillBlobHash {
    fn of(bytes: &[u8]) -> Self {
        Self(hex::encode(Sha256::digest(bytes)))
    }

    fn path(&self) -> Result<PathBuf> {
        ensure!(
            self.0.len() == 64
                && self
                    .0
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || matches!(byte, b'a'..=b'f')),
            "invalid skill blob hash"
        );
        Ok(Path::new(SKILL_BLOBS).join(&self.0))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSkillState<Content> {
    format: u32,
    state: SkillState<Content>,
}

fn map_drafts<From, To>(
    drafts: BTreeMap<String, Draft<From>>,
    map: &mut impl FnMut(From) -> Result<To>,
) -> Result<BTreeMap<String, Draft<To>>> {
    drafts
        .into_iter()
        .map(|(id, draft)| {
            let source = match draft.source {
                Candidate::Delivery => Candidate::Delivery,
                Candidate::Agent { agent, files } => Candidate::Agent {
                    agent,
                    files: map_skill_files(files, map)?,
                },
                Candidate::Tool {
                    folder,
                    snapshot,
                    changes,
                } => Candidate::Tool {
                    folder,
                    snapshot: map_managed_skill(snapshot, map)?,
                    changes: changes
                        .map(|changes| {
                            Ok::<_, anyhow::Error>(ToolSkillChanges {
                                changed_paths: changes.changed_paths,
                                removed_paths: changes.removed_paths,
                                previous: map_skill_files(changes.previous, map)?,
                                previous_modes: changes.previous_modes,
                            })
                        })
                        .transpose()?,
                },
            };
            Ok((
                id,
                Draft {
                    name: draft.name,
                    scope: draft.scope,
                    base: draft.base,
                    source,
                    web: draft.web,
                    twin: draft.twin,
                    same: draft.same,
                },
            ))
        })
        .collect()
}

fn map_variants<From, To>(
    variants: Variants<From>,
    map: &mut impl FnMut(From) -> Result<To>,
) -> Result<Variants<To>> {
    Ok(Variants {
        shared: variants
            .shared
            .map(|files| map_skill_files(files, map))
            .transpose()?,
        tools: variants
            .tools
            .into_iter()
            .map(|(tool, files)| Ok((tool, map_skill_files(files, map)?)))
            .collect::<Result<_>>()?,
        shared_modes: variants.shared_modes,
        tool_modes: variants.tool_modes,
        shared_reviewed: variants.shared_reviewed,
        missed_tools: variants.missed_tools,
        reviewed_tools: variants.reviewed_tools,
        written_in: variants.written_in,
        saved_by: variants.saved_by,
        restored: variants.restored,
        installed_at: variants.installed_at,
        updated_at: variants.updated_at,
    })
}

fn map_skill_state<From, To>(
    state: SkillState<From>,
    map: &mut impl FnMut(From) -> Result<To>,
) -> Result<SkillState<To>> {
    let proposals = map_drafts(state.proposals, map)?;
    let parked = map_drafts(state.parked, map)?;
    let outdated_drafts = map_drafts(state.outdated_drafts, map)?;
    let kept = state
        .kept
        .into_iter()
        .map(|(name, variants)| Ok((name, map_variants(variants, map)?)))
        .collect::<Result<_>>()?;
    let approved_local = state
        .approved_local
        .into_iter()
        .map(|(path, skill)| Ok((path, map_managed_skill(skill, map)?)))
        .collect::<Result<_>>()?;
    let sent = state
        .sent
        .into_iter()
        .map(|sent| {
            Ok(sent::SentEdit {
                id: sent.id,
                name: sent.name,
                tool: sent.tool,
                tools: sent.tools,
                before: map_skill_files(sent.before, map)?,
                before_modes: sent.before_modes,
                before_by: sent.before_by,
                reviewed: sent.reviewed,
                after: map_skill_files(sent.after, map)?,
                after_modes: sent.after_modes,
                at: sent.at,
                twin: sent.twin,
                own: sent
                    .own
                    .into_iter()
                    .map(|(tool, own)| {
                        Ok((
                            tool,
                            sent::OwnText {
                                folder: own.folder,
                                files: map_skill_files(own.files, map)?,
                                modes: own.modes,
                            },
                        ))
                    })
                    .collect::<Result<_>>()?,
                left_out: sent.left_out,
                picked: sent.picked,
            })
        })
        .collect::<Result<_>>()?;
    let flowed = state
        .flowed
        .into_iter()
        .map(|flowed| {
            Ok(sent::FlowedSave {
                id: flowed.id,
                name: flowed.name,
                agent: flowed.agent,
                web_card: flowed.web_card,
                tools: flowed.tools,
                left_out: flowed.left_out,
                before: map_skill_files(flowed.before, map)?,
                before_modes: flowed.before_modes,
                before_by: flowed.before_by,
                reviewed: flowed.reviewed,
                after: map_skill_files(flowed.after, map)?,
                after_modes: flowed.after_modes,
                texts: flowed.texts,
                at: flowed.at,
                joined: flowed.joined,
                answer: flowed
                    .answer
                    .map(|answer| {
                        Ok::<_, anyhow::Error>(sent::AnsweredCard {
                            card_id: answer.card_id,
                            dismissed: answer.dismissed,
                            drafts: map_drafts(answer.drafts, map)?,
                            parked: map_drafts(answer.parked, map)?,
                            saved: answer.saved,
                            previous: answer.previous.map(|v| map_variants(v, map)).transpose()?,
                            adopted: answer.adopted,
                            decline_added: answer.decline_added,
                            after_revision: answer.after_revision,
                        })
                    })
                    .transpose()?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(SkillState {
        proposals,
        kept,
        ignored: state.ignored,
        approved_local,
        review_holds: state.review_holds,
        sent,
        released: state.released,
        quiet: state.quiet,
        saved: state.saved,
        parked,
        outdated: state.outdated,
        outdated_drafts,
        flowed,
        replaced: state.replaced,
        declined: state.declined,
        kept_twins: state.kept_twins,
        removed_by_hand_at: state.removed_by_hand_at,
    })
}

fn map_skill_files<From, To>(
    files: BTreeMap<PathBuf, From>,
    map: &mut impl FnMut(From) -> Result<To>,
) -> Result<BTreeMap<PathBuf, To>> {
    files
        .into_iter()
        .map(|(path, content)| Ok((path, map(content)?)))
        .collect()
}

fn map_managed_skill<From, To>(
    skill: ManagedSkill<From>,
    map: &mut impl FnMut(From) -> Result<To>,
) -> Result<ManagedSkill<To>> {
    Ok(ManagedSkill {
        tool: skill.tool,
        directories: skill.directories,
        files: skill
            .files
            .into_iter()
            .map(|(path, snapshot)| {
                let Snapshot::File { bytes, mode } = snapshot else {
                    bail!("a managed skill asset is not a regular file");
                };
                Ok((
                    path,
                    Snapshot::File {
                        bytes: map(bytes)?,
                        mode,
                    },
                ))
            })
            .collect::<Result<_>>()?,
    })
}

pub(crate) struct SkillStore {
    root: FileRoot,
    seen: Snapshot,
    state: SkillState,
}

impl SkillStore {
    pub(crate) fn open(data: &Path) -> Result<Self> {
        let root = FileRoot::open(data)?.with_private_directories();
        let seen = root.read(Path::new(SKILL_STATE), false)?;
        let mut state = match &seen {
            Snapshot::File { bytes, .. } => {
                let stored = decode_skill_state(bytes)?;
                let mut cache = BTreeMap::<String, Vec<u8>>::new();
                map_skill_state(stored.state, &mut |hash| {
                    if let Some(bytes) = cache.get(&hash.0) {
                        return Ok(bytes.clone());
                    }
                    let blob = hash.path()?;
                    let Snapshot::File { bytes, .. } = root.read_private(&blob, None)? else {
                        bail!("missing personal skill blob");
                    };
                    ensure!(
                        SkillBlobHash::of(&bytes).0 == hash.0,
                        "damaged personal skill blob"
                    );
                    cache.insert(hash.0.clone(), bytes.clone());
                    Ok(bytes)
                })?
            }
            Snapshot::Absent => SkillState::default(),
            _ => bail!("unexpected personal skill store file type"),
        };
        state.set_aside_outdated()?;
        // 0.23.0 stored one card for every save of the same skill, with no
        // save time: they become one card that asks.
        state.collapse_agent_drafts();
        // Cards stored before the same change in several tools became one
        // card are one card from the first read (UX-SKILL-53).
        state.fold_same_tool_changes(&BTreeSet::new(), &mut BTreeSet::new())?;
        Ok(Self { root, seen, state })
    }

    fn save(mut self) -> Result<Snapshot> {
        // This save may change the skill others were suggested for.
        self.state.set_aside_outdated()?;
        let mut saved = BTreeSet::new();
        let mut added_blob = false;
        let state = StoredSkillState {
            format: SKILL_STATE_FORMAT,
            state: map_skill_state(self.state, &mut |bytes| {
                let hash = SkillBlobHash::of(&bytes);
                if saved.insert(hash.0.clone()) {
                    let path = hash.path()?;
                    match self.root.read_private(&path, Some(&bytes))? {
                        Snapshot::Absent => {
                            let desired = Snapshot::file(bytes.clone());
                            ensure!(
                                self.root.apply(&path, &Snapshot::Absent, &desired, false)?
                                    == ApplyOutcome::Applied,
                                "personal skill blob changed while saving"
                            );
                            added_blob = true;
                        }
                        Snapshot::File { bytes: current, .. } if current == bytes => (),
                        _ => bail!("damaged personal skill blob"),
                    }
                }
                Ok(hash)
            })?,
        };
        if added_blob {
            self.root.sync_directory(Path::new(SKILL_BLOBS))?;
            self.root.sync_directory(Path::new(""))?;
        }
        let next = Snapshot::file(serde_json::to_vec(&state)?);
        if self.seen == next {
            return Ok(next);
        }
        ensure!(
            self.root
                .apply(Path::new(SKILL_STATE), &self.seen, &next, false)?
                == ApplyOutcome::Applied,
            "personal skill state changed during the operation"
        );
        self.root.sync_directory(Path::new(""))?;
        Ok(next)
    }
}

fn decode_skill_state(bytes: &[u8]) -> Result<StoredSkillState<SkillBlobHash>> {
    let stored: StoredSkillState<_> =
        serde_json::from_slice(bytes).context(UnsupportedRulesyncState)?;
    ensure!(
        stored.format == SKILL_STATE_FORMAT,
        UnsupportedRulesyncState
    );
    Ok(stored)
}

/// Check the rulesync schema before recovering or modifying tool paths.
pub(crate) fn check_skill_format(data: &Path) -> Result<()> {
    let path = Path::new(SKILL_STATE);
    match std::fs::symlink_metadata(data.join(path)) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
        Ok(_) => {}
    }
    match FileRoot::open(data)?
        .with_private_directories()
        .read(path, false)?
    {
        Snapshot::File { bytes, .. } => {
            decode_skill_state(&bytes)?;
        }
        Snapshot::Absent => {}
        _ => bail!("unexpected personal skill store file type"),
    }
    Ok(())
}

/// Read under the same setup lock as the renderer and proposal operations.
pub(crate) fn saved_skill_deliveries(data: &Path) -> Result<SavedSkillDeliveries> {
    let state = SkillStore::open(data)?.state;
    let mut catch_up: BTreeMap<SavedSkillTool, ApprovedSkills> = BTreeMap::new();
    for (name, skill) in &state.kept {
        if state.review_holds.contains_key(name) {
            continue;
        }
        if let Some(files) = &skill.shared {
            for &tool in &skill.missed_tools {
                if skill.tools.contains_key(&tool) {
                    continue;
                }
                let source = catch_up.entry(tool).or_default();
                source.files.insert(name.clone(), files.clone());
                source
                    .modes
                    .insert(name.clone(), skill.shared_modes.clone());
            }
        }
    }
    let names = rulesync_personal::PERSONAL_TARGETS
        .iter()
        .map(|target| {
            let names = state
                .kept
                .iter()
                .filter(|(_, skill)| skill.applies_to(target.tool))
                .map(|(name, _)| name.clone())
                .chain(state.review_holds.keys().cloned())
                .collect();
            (target.tool, names)
        })
        .collect();
    Ok(SavedSkillDeliveries {
        folders: state.approved_local,
        names,
        catch_up,
    })
}

/// Whether the copy of `name` a returned tool holds may get the shared text
/// it missed without a question: no file comes or goes away that it can run,
/// and the text adds nothing that runs, the checks a plain save passes for
/// the tools that were there. `None` when it holds no copy to give it to.
pub(crate) fn catch_up_is_plain(
    home: &SkillHome,
    tool: SavedSkillTool,
    name: &str,
    shared: &SkillFiles,
    modes: Option<&SkillModes>,
) -> Option<bool> {
    let mut plain = None;
    for root in rulesync_personal::PERSONAL_TARGETS
        .iter()
        .filter(|target| target.tool == tool)
        .flat_map(|target| target.skill_roots())
    {
        let Ok(Some(current)) = home.package(&Path::new(root).join(name), tool) else {
            continue;
        };
        let before = current.files();
        let held = current.modes();
        let same = current.files.len() == before.len()
            && before.keys().all(|path| shared.contains_key(path))
            && shared
                .keys()
                .all(|path| before.contains_key(path) || sent::is_document(path))
            && !crate::rulesync_routes::skill_text_adds_a_command(&before, shared)
            && crate::rulesync_routes::web_suggestions::plain_skill_files(name, &before, shared)
                .is_ok()
            && shared.iter().all(|(path, bytes)| {
                let was = held.files.get(path);
                let will = modes.and_then(|modes| modes.files.get(path));
                (before.get(path) == Some(bytes) && (will.is_none() || will == was))
                    || !was.into_iter().chain(will).any(|mode| mode.can_run())
            });
        if !same {
            return Some(false);
        }
        plain = Some(true);
    }
    plain
}

/// These tools hold the shared text they missed while their folder was gone.
pub(crate) fn settle_caught_up(data: &Path, tools: &[(&str, SavedSkillTool)]) -> Result<()> {
    if tools.is_empty() {
        return Ok(());
    }
    let mut store = SkillStore::open(data)?;
    for (name, tool) in tools {
        if let Some(skill) = store.state.kept.get_mut(*name) {
            skill.missed_tools.remove(tool);
        }
    }
    store.save()?;
    Ok(())
}

pub(crate) fn retained_new_skill_folders<'a>(
    data: &Path,
    mut folders: impl Iterator<Item = (&'a Path, &'a str)>,
) -> Result<BTreeSet<PathBuf>> {
    let Some(first) = folders.next() else {
        return Ok(BTreeSet::new());
    };
    let state = SkillStore::open(data)?.state;
    Ok(std::iter::once(first)
        .chain(folders)
        .filter(|(folder, name)| {
            // A removed skill's own folder, when Restore comes before the
            // removal was carried out.
            if state.released.contains(*folder) {
                return true;
            }
            if let Some(hold) = state.review_holds.get(*name) {
                if let Some(Draft {
                    source: Candidate::Tool { folder: source, .. },
                    ..
                }) = state.proposals.get(&hold.proposal)
                {
                    return source.as_path() == *folder;
                }
            }
            state.kept.get(*name).is_some_and(|variants| {
                if variants.shared.is_some() {
                    // The folder the person wrote the skill in and shared it
                    // from, however many tools it reached since.
                    variants.written_in.as_deref() == Some(*folder)
                        || (variants.shared_reviewed.len() == 1
                            && state.approved_local.contains_key(*folder))
                } else {
                    variants.tools.len() == 1
                        && rulesync_personal::PERSONAL_TARGETS.iter().any(|target| {
                            target.skill_roots().any(|root| folder.starts_with(root))
                                && variants.tools.contains_key(&target.tool)
                        })
                }
            })
        })
        .map(|(folder, _)| folder.to_owned())
        .collect())
}

#[cfg(test)]
fn approved_skill_sources(data: &Path, target: &str) -> Result<BTreeMap<String, SkillFiles>> {
    let target = rulesync_personal::personal_target(target).context("unknown test tool")?;
    Ok(SkillStore::open(data)?
        .state
        .sources_matching(target.tool, None)
        .files)
}

#[cfg(test)]
pub(crate) fn accept_only_tool_proposal(
    setup: &Setup,
    scope: Option<SavedSkillScope>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SkillProposal> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    ensure!(
        store.state.proposals.len() == 1,
        "expected one tool skill proposal"
    );
    let id = store
        .state
        .proposals
        .first_key_value()
        .context("missing tool proposal")?
        .0
        .clone();
    let prepared = prepare_skill_review(setup, &mut store, &id, scope, |_| Ok(()), render, None)?;
    let token = prepared.preview.token.clone();
    let proposal = prepared.proposal.clone();
    accept_skill_review(setup, store, prepared, Some(&token))
        .map_err(|error| anyhow::anyhow!("{error:?}"))?;
    Ok(proposal)
}

#[cfg(test)]
pub(crate) fn review_only_tool_proposal(
    setup: &Setup,
    token: Option<&str>,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<SaveSkillResult, ServerError> {
    let _lock = setup.lock().map_err(failed_store)?;
    let mut store = SkillStore::open(&setup.data).map_err(failed_store)?;
    let (id, draft) = store
        .state
        .proposals
        .first_key_value()
        .context("missing tool skill proposal")
        .map_err(conflict)?;
    let id = id.clone();
    let scope = (!matches!(draft.source, Candidate::Delivery)).then_some(SavedSkillScope::Shared);
    let prepared = prepare_skill_review(setup, &mut store, &id, scope, |_| Ok(()), render, None)
        .map_err(conflict)?;
    if token.is_some() {
        accept_skill_review(setup, store, prepared, token)
    } else {
        Ok(SaveSkillResult::ReviewPreview {
            proposal: prepared.proposal,
            delivery: prepared.preview,
        })
    }
}

/// Save a skill as the person would, for tests.
#[cfg(test)]
pub(crate) fn keep_for_test(
    setup: &Setup,
    name: &str,
    scope: SavedSkillScope,
    files: SkillFiles,
) -> Result<()> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    store.state.flowed.retain(|old| old.name != name);
    store.state.keep(name, scope, files, SkillModes::default());
    store.save()?;
    Ok(())
}

/// Put a tool folder on the person's skip list, for tests.
#[cfg(test)]
pub(crate) fn ignore_for_test(setup: &Setup, folder: &Path) -> Result<()> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    store
        .state
        .ignored
        .insert(folder.to_owned(), "left out by the person".into());
    store.save()?;
    Ok(())
}

/// Leave this folder's copy out as it now is, the way "Leave it out" on a
/// card of its own does, for tests.
#[cfg(test)]
pub(crate) fn leave_out_for_test(setup: &Setup, folder: &Path, tool: SavedSkillTool) -> Result<()> {
    let _lock = setup.lock()?;
    let current = SkillHome::open(&setup.home)?.package(folder, tool)?;
    let mut store = SkillStore::open(&setup.data)?;
    let read = fingerprint(&current.context("no copy there")?)?;
    store.state.ignored.insert(folder.to_owned(), read);
    store.save()?;
    Ok(())
}

/// Store each tool copy folded into a card as a card of its own again, the
/// way cards were stored before the fold, for tests.
#[cfg(test)]
pub(crate) fn unfold_same_for_test(setup: &Setup) -> Result<usize> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let scanning = SkillHome::open(&setup.home)?;
    let mut split = Vec::new();
    for draft in store.state.proposals.values_mut() {
        let Candidate::Tool { changes, .. } = &draft.source else {
            continue;
        };
        let changes = changes.clone();
        for copy in std::mem::take(&mut draft.same) {
            let snapshot = scanning
                .package(&copy.folder, copy.tool)?
                .context("the copy is gone")?;
            split.push(Draft {
                name: draft.name.clone(),
                scope: SavedSkillScope::Tool { tool: copy.tool },
                base: draft.base.clone(),
                source: Candidate::Tool {
                    folder: copy.folder,
                    snapshot,
                    changes: changes.clone(),
                },
                web: None,
                twin: None,
                same: Vec::new(),
            });
        }
    }
    let count = split.len();
    for draft in split {
        store.state.proposals.insert(fingerprint(&draft)?, draft);
    }
    store.save()?;
    Ok(count)
}

/// Propose a skill as an AI tool's `save_skill` would, for tests.
#[cfg(test)]
pub(crate) fn propose_for_test(
    setup: &Setup,
    agent: &str,
    request: &SaveSkillRequest,
) -> Result<SkillProposal> {
    let files = skills::uploaded_files(request)?;
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let proposal = store.state.propose_agent(Draft {
        base: store.state.revision(&request.name)?,
        name: request.name.clone(),
        scope: request.scope,
        source: Candidate::Agent {
            agent: agent.into(),
            files,
        },
        web: None,
        twin: None,
        same: Vec::new(),
    })?;
    store.save()?;
    Ok(proposal)
}

/// An AI tool's save as `save_skill` files it: the skill already there under
/// another name, or else the new card.
#[cfg(test)]
pub(crate) fn send_for_test(
    setup: &Setup,
    agent: &str,
    request: &SaveSkillRequest,
) -> Result<Option<SaveSkillResult>> {
    let files = skills::uploaded_files(request)?;
    let same = SkillStore::open(&setup.data)?
        .state
        .same_skill_elsewhere(&request.name, &files);
    if same.is_none() {
        propose_for_test(setup, agent, request)?;
    }
    Ok(same)
}

/// Put the skill of this waiting card under an interrupted review, as a crash
/// in the middle of the person's answer leaves it.
#[cfg(test)]
pub(crate) fn hold_for_test(setup: &Setup, card: &str) -> Result<()> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let draft = store.state.proposals.get(card).context("no such card")?;
    let (name, scope) = (draft.name.clone(), draft.scope);
    store.state.review_holds.insert(
        name,
        ReviewHold {
            proposal: card.into(),
            scope,
        },
    );
    store.save()?;
    Ok(())
}

/// Leave an answer cut off before it wrote anything.
#[cfg(test)]
pub(crate) fn cut_off_for_test(
    setup: &Setup,
    card: &str,
    scope: SavedSkillScope,
    render: impl Fn(&str, &SkillPackages) -> Result<SkillFiles>,
) -> Result<()> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    let approved = prepare_skill_review(
        setup,
        &mut store,
        card,
        Some(scope),
        |_| Ok(()),
        render,
        None,
    )?;
    let mut checkpoint = SkillStore::open(&setup.data)?;
    hold_review(&mut checkpoint.state, &approved);
    checkpoint.save().map(|_| ())
}

/// Store AI tool saves as 0.23.0 did: one card for each save, kept apart.
#[cfg(test)]
pub(crate) fn stack_for_test(setup: &Setup, saves: &[(&str, &SaveSkillRequest)]) -> Result<()> {
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    for (agent, request) in saves {
        let draft = Draft {
            base: store.state.revision(&request.name)?,
            name: request.name.clone(),
            scope: request.scope,
            source: Candidate::Agent {
                agent: (*agent).into(),
                files: skills::uploaded_files(request)?,
            },
            web: None,
            twin: None,
            same: Vec::new(),
        };
        store.state.proposals.insert(fingerprint(&draft)?, draft);
    }
    store.save()?;
    Ok(())
}

pub(crate) fn authored_rows() -> Result<Vec<InstalledSkillRow>> {
    let setup = Setup::system()?;
    if !setup.data.try_exists()? {
        return Ok(Vec::new());
    }
    SkillStore::open(&setup.data)?.state.rows()
}

/// The names of the skills saved or accepted into Wenlan's skill store,
/// and of those whose review was cut off, from one read of the store.
pub(crate) fn kept_and_held_skill_names(
    data: &Path,
) -> Result<(BTreeSet<String>, BTreeSet<String>)> {
    if !data.try_exists()? {
        return Ok(Default::default());
    }
    let state = SkillStore::open(data)?.state;
    Ok((
        state.kept.into_keys().collect(),
        state.review_holds.into_keys().collect(),
    ))
}

/// The saved skills with a key-like file in any of their copies (the one
/// for all tools or one tool's own).
pub(crate) fn kept_skill_key_names(data: &Path) -> Result<BTreeSet<String>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    let state = SkillStore::open(data)?.state;
    Ok(state
        .kept
        .into_iter()
        .filter(|(_, variants)| {
            variants
                .shared
                .iter()
                .chain(variants.tools.values())
                .flat_map(|files| files.values())
                .any(|bytes| {
                    wenlan_core::rulesync_personal::credentials::contains_credential_bytes(bytes)
                })
        })
        .map(|(name, _)| name)
        .collect())
}

/// The names of the skills saved or accepted into Wenlan's skill store.
pub(crate) fn kept_skill_names(data: &Path) -> Result<BTreeSet<String>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    Ok(SkillStore::open(data)?.state.kept.into_keys().collect())
}

/// The AI tool that saved each kept skill, for the skills one did.
pub(crate) fn kept_skill_savers(data: &Path) -> Result<BTreeMap<String, String>> {
    if !data.try_exists()? {
        return Ok(BTreeMap::new());
    }
    Ok(SkillStore::open(data)?
        .state
        .kept
        .into_iter()
        .filter_map(|(name, variants)| Some((name, variants.saved_by?)))
        .collect())
}

/// The tool folders the person chose to leave out of Wenlan (removed from
/// Wenlan, or kept out from a card): Wenlan never puts a skill back there.
pub(crate) fn ignored_skill_folders(data: &Path) -> Result<BTreeSet<PathBuf>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    Ok(SkillStore::open(data)?.state.ignored.into_keys().collect())
}

/// The skills the person kept for some tools only ("Keep only" on a new
/// skill's card): the tools each is kept for. A skill kept for every tool
/// is not listed.
pub(crate) fn kept_for_tools_only(data: &Path) -> Result<BTreeMap<String, Vec<SavedSkillTool>>> {
    if !data.try_exists()? {
        return Ok(BTreeMap::new());
    }
    Ok(SkillStore::open(data)?
        .state
        .kept
        .into_iter()
        .filter(|(_, variants)| variants.shared.is_none() && !variants.tools.is_empty())
        .map(|(name, variants)| (name, variants.tools.into_keys().collect()))
        .collect())
}

/// Saved skills a restore took out of the tools, and no tool got again since.
pub(crate) fn restored_skills(data: &Path) -> Result<BTreeSet<String>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    Ok(SkillStore::open(data)?
        .state
        .kept
        .into_iter()
        .filter(|(_, kept)| {
            kept.restored && kept.shared_reviewed.is_empty() && kept.reviewed_tools.is_empty()
        })
        .map(|(name, _)| name)
        .collect())
}

/// The skills the person saved and accepted, for `read_skill`: the shared
/// copy when there is one, otherwise the first tool's copy. Proposals are
/// never included.
pub(crate) fn kept_skill_sources(
    data: &Path,
) -> Result<
    Vec<(
        String,
        wenlan_types::held_skills::HeldSkillScope,
        SkillFiles,
    )>,
> {
    use wenlan_types::held_skills::HeldSkillScope;
    if !data.try_exists()? {
        return Ok(Vec::new());
    }
    let state = SkillStore::open(data)?.state;
    let mut out = Vec::new();
    for (name, variants) in state.kept {
        if let Some(files) = variants.shared {
            out.push((name, HeldSkillScope::Every, files));
        } else if let Some(files) = variants.tools.values().next().cloned() {
            // Every tool kept with these same files.
            let mut tools = Vec::new();
            for (tool, kept) in &variants.tools {
                if *kept == files {
                    tools.push(
                        serde_json::to_value(tool)?
                            .as_str()
                            .context("saved skill tool id")?
                            .to_string(),
                    );
                }
            }
            out.push((name, HeldSkillScope::Tools { tools }, files));
        }
    }
    Ok(out)
}

/// Called only after the registry's person check. The applier reconciles
/// the removed source and preserves every destination's recorded original.
pub(crate) fn remove_saved_source(name: &str) -> Result<bool> {
    remove_saved_source_in(&Setup::system()?, name)
}

pub(crate) fn remove_saved_source_in(setup: &Setup, name: &str) -> Result<bool> {
    if !setup.data.try_exists()? {
        return Ok(false);
    }
    let _lock = setup.lock()?;
    let mut store = SkillStore::open(&setup.data)?;
    if !store.state.remove_kept(name)? {
        return Ok(false);
    }
    store.save()?;
    Ok(true)
}

/// A skill the person removed from Wenlan left these folders, each changed
/// in its tool: they stay there as they are now and are not offered for
/// take-in again, until they are edited. Called under the setup lock.
pub(crate) fn leave_kept_copies(
    home: &Path,
    data: &Path,
    name: &str,
    folders: &[(PathBuf, SavedSkillTool)],
) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    ensure!(
        !store.state.review_holds.contains_key(name),
        "Finish the interrupted skill review before removing this skill."
    );
    let home = SkillHome::open(home)?;
    for (folder, tool) in folders {
        // One Wenlan cannot read is not offered either.
        if let Ok(Some(current)) = home.package(folder, *tool) {
            store
                .state
                .ignored
                .insert(folder.clone(), fingerprint(&current)?);
        }
    }
    // A waiting change to the removed skill would bring it back.
    store
        .state
        .proposals
        .retain(|_, draft| draft.name != name || matches!(draft.source, Candidate::Agent { .. }));
    store.save()?;
    Ok(())
}

/// What the skip list holds for a copy the person deleted by hand from one
/// tool while other tools still hold it (see `Setup::gone_copy`).
pub(crate) const REMOVED_BY_HAND: &str = "removed by the person";

/// Put each folder on the person's skip list as one they removed by hand:
/// no sync puts it back, and its tile says they removed it there. Called
/// under the setup lock.
pub(crate) fn leave_out_removed_copies(data: &Path, folders: &BTreeSet<PathBuf>) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    let at = sent::now();
    for folder in folders {
        store
            .state
            .ignored
            .insert(folder.clone(), REMOVED_BY_HAND.to_owned());
        store.state.removed_by_hand_at.insert(folder.clone(), at);
    }
    // One that is back, or that became something else, is not told any more.
    let SkillState {
        ignored,
        removed_by_hand_at,
        ..
    } = &mut store.state;
    removed_by_hand_at
        .retain(|folder, _| ignored.get(folder).map(String::as_str) == Some(REMOVED_BY_HAND));
    store.save()?;
    Ok(())
}

/// The folders on the skip list that the person removed by hand.
pub(crate) fn removed_by_hand_folders(data: &Path) -> Result<BTreeSet<PathBuf>> {
    if !data.try_exists()? {
        return Ok(BTreeSet::new());
    }
    Ok(SkillStore::open(data)?
        .state
        .ignored
        .into_iter()
        .filter(|(_, mark)| mark == REMOVED_BY_HAND)
        .map(|(folder, _)| folder)
        .collect())
}

/// The folders the person removed by hand that are still left out, each with
/// when Wenlan saw it. One left out before Wenlan kept the time is not here.
pub(crate) fn removed_by_hand_times(data: &Path) -> Result<BTreeMap<PathBuf, u64>> {
    if !data.try_exists()? {
        return Ok(BTreeMap::new());
    }
    let state = SkillStore::open(data)?.state;
    Ok(state
        .removed_by_hand_at
        .into_iter()
        .filter(|(folder, _)| {
            state.ignored.get(folder).map(String::as_str) == Some(REMOVED_BY_HAND)
        })
        .collect())
}

/// Undo of [`leave_kept_copies`]: the folders are the skill's again.
pub(crate) fn take_back_kept_copies(data: &Path, folders: &[PathBuf]) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    // Every folder, not only up to the first one listed.
    let mut changed = false;
    for folder in folders {
        changed |= store.state.ignored.remove(folder).is_some();
    }
    if changed {
        store.save()?;
    }
    Ok(())
}

/// A folder the person removed by hand is in its tool again (they put it
/// back, or copied it there): it is no longer left out, and its tile no
/// longer says they removed it. Other skip-list entries stay.
pub(crate) fn forget_removed_by_hand(data: &Path, folders: &BTreeSet<PathBuf>) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    let mut changed = false;
    for folder in folders {
        if store.state.ignored.get(folder).map(String::as_str) == Some(REMOVED_BY_HAND) {
            store.state.ignored.remove(folder);
            changed = true;
        }
    }
    if changed {
        store.save()?;
    }
    Ok(())
}

/// Folders a removed skill was written in. Removing the skill takes the
/// copies away and leaves these as the person wrote them.
pub(crate) fn released_skill_folders(data: &Path) -> Result<BTreeSet<PathBuf>> {
    Ok(SkillStore::open(data)?.state.released)
}

/// Called under the setup lock after restoration undoes all managed writes.
pub(crate) fn clear_delivery_state(data: &Path) -> Result<()> {
    let mut store = SkillStore::open(data)?;
    if store.seen != Snapshot::Absent {
        store.state.clear_delivery_state();
        store.save()?;
    }
    Ok(())
}

pub(crate) struct SkillHome {
    dir: Dir,
    root: FileRoot,
}

impl SkillHome {
    pub(crate) fn open(home: &Path) -> Result<Self> {
        let root = FileRoot::open_home(home)?;
        let parent = Dir::open_ambient_dir(
            home.parent().context("tool home has no parent")?,
            cap_std::ambient_authority(),
        )?;
        let dir = parent.open_dir_nofollow(Path::new(
            home.file_name().context("tool home has no name")?,
        ))?;
        Ok(Self { dir, root })
    }

    fn below(&self, path: &Path) -> Result<Option<Dir>> {
        let mut dir = self.dir.try_clone()?;
        for component in path.components() {
            let Component::Normal(name) = component else {
                bail!("invalid tool skill path");
            };
            dir = match dir.open_dir_nofollow(Path::new(name)) {
                Ok(dir) => dir,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error.into()),
            };
        }
        Ok(Some(dir))
    }

    fn candidates(&self, unmanaged: &BTreeSet<PathBuf>) -> BTreeMap<PathBuf, SavedSkillTool> {
        let mut paths = BTreeMap::new();
        for target in rulesync_personal::PERSONAL_TARGETS {
            for root in target.skill_roots() {
                let path = Path::new(root);
                if path.ancestors().any(|path| unmanaged.contains(path))
                    || !self
                        .dir
                        .symlink_metadata(path)
                        .is_ok_and(|metadata| metadata.is_dir())
                {
                    continue;
                }
                let Ok(Some(dir)) = self.below(path) else {
                    continue;
                };
                let Ok(entries) = dir.entries() else {
                    continue;
                };
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name.to_str().is_some_and(skills::skill_name)
                        && entry.file_type().is_ok_and(|kind| kind.is_dir())
                    {
                        paths.insert(path.join(name), target.tool);
                    }
                }
            }
        }
        paths
    }

    fn package(&self, folder: &Path, tool: SavedSkillTool) -> Result<Option<ManagedSkill>> {
        #[cfg(windows)]
        self.root.read(folder, false)?;
        let Some(dir) = self.below(folder)? else {
            return Ok(None);
        };
        match dir.symlink_metadata("SKILL.md") {
            Ok(metadata) if metadata.is_file() => {}
            Ok(_) => bail!("skill entry is not a regular file"),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        let mut package = PackageRead {
            files: BTreeMap::new(),
            directories: BTreeMap::from([(PathBuf::new(), FileMode::of(&dir.dir_metadata()?))]),
            bytes: 0,
            entries: 0,
            credentials: Vec::new(),
            withheld: BTreeMap::new(),
        };
        self.read_files(&dir, folder, Path::new(""), &mut package)?;
        // Only the resolver an owned Wenlan bundle shipped before its
        // variable was renamed is let through the key check.
        let marker = match package.files.get(Path::new(".wenlan-managed")) {
            Some(Snapshot::File { bytes, .. }) => Some(bytes.clone()),
            _ => None,
        };
        for (path, snapshot) in std::mem::take(&mut package.withheld) {
            let Snapshot::File { bytes, .. } = &snapshot else {
                continue;
            };
            if wenlan_core::rulesync_adopt::shipped_bundle_resolver(&path, bytes, marker.as_deref())
            {
                package
                    .credentials
                    .retain(|held| *held != folder.join(&path));
                package.files.insert(path, snapshot);
            }
        }
        if !package.credentials.is_empty() {
            return Err(SkillCredentials(package.credentials).into());
        }
        ensure!(
            package.files.contains_key(Path::new("SKILL.md")),
            "the skill changed during discovery"
        );
        Ok(Some(ManagedSkill {
            tool,
            files: package.files,
            directories: package.directories,
        }))
    }

    pub(crate) fn checked_package(
        &self,
        folder: &Path,
        tool: SavedSkillTool,
        baseline: Option<&ManagedSkill>,
        approved: Option<&ManagedSkill>,
    ) -> Result<Option<ManagedSkill>> {
        let current = self.package(folder, tool)?;
        let unchanged = match &current {
            Some(current) => {
                baseline.is_none() && approved.is_none()
                    || unchanged_tool_skill(current, baseline, approved)
            }
            None => !baseline.is_some_and(|skill| skill.files.contains_key(Path::new("SKILL.md"))),
        };
        if !unchanged {
            if current.is_none() {
                return Err(MissingSkillCopy.into());
            }
            bail!("This skill has local edits. Run `wenlan rules status --sync` to review them.");
        }
        Ok(current)
    }

    fn read_files(
        &self,
        dir: &Dir,
        folder: &Path,
        prefix: &Path,
        result: &mut PackageRead,
    ) -> Result<()> {
        ensure!(
            prefix.components().count() <= MAX_ADOPTED_SKILL_DEPTH,
            "skill assets are too deeply nested"
        );
        for entry in dir.entries()? {
            let entry = entry?;
            let name = entry.file_name();
            let name = name.to_str().context("a skill asset name is not UTF-8")?;
            if skip_skill_asset(name) {
                continue;
            }
            result.entries += 1;
            ensure!(
                result.entries <= MAX_ADOPTED_SKILL_ENTRIES,
                "skill package exceeds the {MAX_ADOPTED_SKILL_ENTRIES} files and directories allowed for import"
            );
            let path = prefix.join(name);
            let kind = entry.file_type()?;
            if kind.is_dir() {
                #[cfg(windows)]
                let child = rulesync_personal::open_windows_tool_dir(dir, Path::new(name))?;
                #[cfg(not(windows))]
                let child = dir.open_dir_nofollow(name)?;
                result
                    .directories
                    .insert(path.clone(), FileMode::of(&child.dir_metadata()?));
                self.read_files(&child, folder, &path, result)?;
                continue;
            }
            ensure!(kind.is_file(), "skill package has an unsafe asset type");
            ensure!(
                result.bytes + entry.metadata()?.len() <= MAX_ADOPTED_SKILL_BYTES,
                "skill package exceeds the {} MiB import limit",
                MAX_ADOPTED_SKILL_BYTES / (1024 * 1024)
            );
            let snapshot = self.root.read(&folder.join(&path), false)?;
            let Snapshot::File { bytes, .. } = &snapshot else {
                bail!("a skill asset changed during discovery");
            };
            result.bytes += bytes.len() as u64;
            ensure!(
                result.bytes <= MAX_ADOPTED_SKILL_BYTES,
                "skill package exceeds the {} MiB import limit",
                MAX_ADOPTED_SKILL_BYTES / (1024 * 1024)
            );
            if contains_credential_bytes(bytes) {
                result.credentials.push(folder.join(&path));
                result.withheld.insert(path, snapshot);
            } else {
                result.files.insert(path, snapshot);
            }
        }
        Ok(())
    }
}

struct PackageRead {
    files: BTreeMap<PathBuf, Snapshot>,
    directories: BTreeMap<PathBuf, FileMode>,
    bytes: u64,
    entries: usize,
    credentials: Vec<PathBuf>,
    /// Files held back by the key check, kept to test the one exception.
    withheld: BTreeMap<PathBuf, Snapshot>,
}

#[derive(Debug)]
struct SkillCredentials(Vec<PathBuf>);

impl std::fmt::Display for SkillCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(CREDENTIAL_FILE_REASON)
    }
}

impl std::error::Error for SkillCredentials {}

fn unchanged_tool_skill(
    current: &ManagedSkill,
    baseline: Option<&ManagedSkill>,
    approved: Option<&ManagedSkill>,
) -> bool {
    baseline.is_some_and(|skill| {
        skill.files == current.files
            // Tools may create previously unseen parents for ignored local
            // state. An approved directory's own mode and existence matter.
            && skill.directories.iter().all(|(path, mode)| current.directories.get(path) == Some(mode))
    })
        || approved.is_some_and(|approved| approved == current)
        || (baseline.is_none()
            && current
                .files
                .contains_key(Path::new(skill_registry::MANAGED_MARKER)))
}

/// Capture unapproved skill bytes. Returned package roots must remain blocked
/// from delivery until the person accepts the observed bytes.
/// The caller holds the setup lock through both discovery and delivery.
pub(crate) struct ToolProposals {
    pub deliveries: BTreeMap<PathBuf, String>,
    pub blocked: BTreeMap<PathBuf, (Code, String)>,
    pub credentials: BTreeMap<PathBuf, Option<String>>,
    /// Blocked folders the sync report leaves unsaid: the older copies of a
    /// skill whose one card is already reported (UX-SKILL-53).
    pub covered: BTreeSet<PathBuf>,
    /// Folders a saved skill's delivery could not be queued for: the
    /// review list is full.
    pub unqueued: BTreeSet<PathBuf>,
}

#[cfg(test)]
pub(crate) fn collect_tool_proposals(
    home: &Path,
    data: &Path,
    managed: &BTreeMap<PathBuf, ManagedSkill>,
    unmanaged: &BTreeSet<PathBuf>,
    enrolled: &BTreeSet<SavedSkillTool>,
) -> Result<ToolProposals> {
    collect_tool_proposals_beside(
        home,
        data,
        managed,
        unmanaged,
        enrolled,
        &BTreeSet::new(),
        Some(&BTreeMap::new()),
        &TakenIn::default(),
    )
}

/// `held` is the skills Wenlan holds from an author or took in, by name.
#[allow(clippy::too_many_arguments)]
pub(crate) fn collect_tool_proposals_beside(
    home: &Path,
    data: &Path,
    managed: &BTreeMap<PathBuf, ManagedSkill>,
    unmanaged: &BTreeSet<PathBuf>,
    enrolled: &BTreeSet<SavedSkillTool>,
    // Tool folders no saved skill's delivery is asked for.
    no_delivery: &BTreeSet<PathBuf>,
    held: Option<&BTreeMap<String, SkillFiles>>,
    taken_in: &TakenIn,
) -> Result<ToolProposals> {
    // What the registry holds, by name. `None` when it could not be read:
    // then no folder counts as taken in already, and none stays quiet.
    let registry_read = held.is_some();
    let nothing = BTreeMap::new();
    let held = held.unwrap_or(&nothing);
    let home_path = home.to_owned();
    let home = SkillHome::open(home)?;
    let mut candidates = home.candidates(unmanaged);
    candidates.extend(
        managed
            .iter()
            .map(|(folder, skill)| (folder.clone(), skill.tool)),
    );
    let mut store = SkillStore::open(data)?;
    // Keep immutable agent drafts and interrupted reviews. Refresh other
    // tool drafts from disk and saved-skill deliveries from enrollment.
    let holds = store.state.review_holds.clone();
    store.state.proposals.retain(|id, draft| {
        matches!(draft.source, Candidate::Agent { .. })
            || holds
                .get(&draft.name)
                .is_some_and(|hold| hold.proposal == *id)
    });
    store.state.quiet.clear();
    store.state.forget_parked_tool_copies();
    let mut blocked = BTreeMap::new();
    let mut credentials = BTreeMap::new();
    let mut covered = BTreeSet::new();
    // Names several tools each hold as their own new skill: settled as one
    // skill after the pass (UX-SKILL-53).
    let leaf = |folder: &Path| {
        folder
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_owned)
    };
    let mut twin_names: BTreeMap<String, usize> = BTreeMap::new();
    if registry_read {
        for folder in candidates
            .keys()
            .filter(|folder| !managed.contains_key(*folder))
        {
            if let Some(name) = leaf(folder) {
                *twin_names.entry(name).or_default() += 1;
            }
        }
        twin_names.retain(|name, count| {
            *count > 1
                && !held.contains_key(name)
                && !store.state.kept.contains_key(name)
                && !holds.contains_key(name)
                && !managed
                    .keys()
                    .any(|other| leaf(other).as_deref() == Some(name))
        });
    }
    let mut work: std::collections::VecDeque<(PathBuf, SavedSkillTool, bool)> = candidates
        .into_iter()
        .map(|(folder, tool)| (folder, tool, false))
        .collect();
    let mut own_copies: BTreeMap<String, Vec<twin::OwnCopy>> = BTreeMap::new();
    loop {
        while let Some((folder, tool, alone)) = work.pop_front() {
            if folder.ancestors().any(|path| unmanaged.contains(path)) {
                continue;
            }
            let baseline = managed.get(&folder);
            let current = match home.package(&folder, tool) {
                Ok(Some(snapshot)) => snapshot,
                problem => {
                    if let Err(error) = &problem {
                        if let Some(protected) = error.downcast_ref::<SkillCredentials>() {
                            let target = rulesync_personal::PERSONAL_TARGETS
                                .iter()
                                .find(|target| target.tool == tool)
                                .map(|target| target.id.to_owned());
                            credentials.extend(
                                protected
                                    .0
                                    .iter()
                                    .map(|path| (path.clone(), target.clone())),
                            );
                            let paths = protected
                                .0
                                .iter()
                                .map(|path| path.display().to_string())
                                .collect::<Vec<_>>()
                                .join(", ");
                            blocked.insert(
                                folder,
                                (
                                    Code::SkillUnreadable,
                                    format!("{CREDENTIAL_FILE_REASON} {paths}"),
                                ),
                            );
                            continue;
                        }
                        #[cfg(windows)]
                        if error
                            .downcast_ref::<std::io::Error>()
                            .is_some_and(|error| error.kind() == ErrorKind::Unsupported)
                        {
                            blocked.insert(folder, (Code::SkillUnreadable, format!("{error:#}")));
                            continue;
                        }
                    }
                    // A managed copy whose whole folder is gone is the
                    // delivery's to settle (`Setup::gone_copy`: put back, or
                    // left out of a tool the person removed it from), never
                    // a notice here; only a folder left without its main
                    // file is the person's to fix.
                    let gone = matches!(problem, Ok(None))
                        && matches!(
                            std::fs::symlink_metadata(home_path.join(&folder)),
                            Err(error) if error.kind() == ErrorKind::NotFound
                        );
                    if !gone
                        && baseline
                            .is_some_and(|skill| skill.files.contains_key(Path::new("SKILL.md")))
                    {
                        let reason = match problem {
                        Err(error) => (Code::SkillUnreadable, format!(
                            "Cannot read this managed skill ({error:#}). Fix the folder and run `wenlan rules status --sync`."
                        )),
                        _ => (Code::SkillEntryMissing, "The managed SKILL.md is missing. Put it back and run `wenlan rules status --sync`.".into()),
                    };
                        blocked.insert(folder, reason);
                    }
                    continue;
                }
            };
            let files = current.files();
            if unchanged_tool_skill(&current, baseline, store.state.approved_local.get(&folder)) {
                continue;
            }
            // The folder a skill was taken in from holds exactly what Wenlan
            // holds: it is not a new skill, and delivery leaves it alone.
            if baseline.is_none()
                && folder
                    .file_name()
                    .and_then(|name| name.to_str())
                    .and_then(|name| held.get(name))
                    == Some(&files)
            {
                continue;
            }
            if baseline.is_none() && !alone {
                if let Some(name) = leaf(&folder).filter(|name| twin_names.contains_key(name)) {
                    own_copies.entry(name).or_default().push(twin::OwnCopy {
                        folder,
                        tool,
                        current,
                    });
                    continue;
                }
            }
            if store.state.ignored.get(&folder) == Some(&fingerprint(&current)?) {
                // A skill only this tool has, that the person chose to leave
                // there (or removed from Wenlan), stays there and says nothing.
                if baseline.is_none() {
                    continue;
                }
                blocked.insert(
                folder,
                (
                    Code::SkillDismissed,
                    "You dismissed these skill changes. Edit the skill to propose a new version."
                        .into(),
                ),
            );
                continue;
            }
            let Some(name) = folder
                .file_name()
                .and_then(|name| name.to_str())
                .filter(|name| skills::skill_name(name))
            else {
                blocked.insert(folder, (Code::SkillNameInvalid, "Rename the skill folder to use lowercase letters, digits, and hyphens, then run `wenlan rules status --sync`.".into()));
                continue;
            };
            if holds.contains_key(name) {
                blocked.insert(folder, (Code::SkillReviewInterrupted, format!(
                "This skill has an interrupted review. Run `{PENDING_SKILLS_COMMAND}` to review it again."
            )));
                continue;
            }
            let changes =
                baseline.and_then(|baseline| ToolSkillChanges::between(baseline, &current));
            let validation = match &changes {
                Some(changes) => skills::preview_changes(
                    name,
                    &files,
                    &changes.previous,
                    &changes.changed_paths,
                    &changes.removed_paths,
                )
                .map(|_| ()),
                None => skills::preview(name, &files).map(|_| ()),
            };
            // A new skill under a name Wenlan holds nothing for, in any tool,
            // stays in its tool and asks nothing (UX-SKILL-46).
            let quiet = baseline.is_none()
                && changes.is_none()
                && registry_read
                && !held.contains_key(name)
                && !store.state.kept.contains_key(name)
                && !managed
                    .keys()
                    .any(|other| other.file_name().is_some_and(|leaf| leaf == name));
            if let Err(error) = validation {
                // One Wenlan cannot take in stays where it is just the same.
                if !quiet {
                    blocked.insert(folder, (Code::SkillProposalFailed, format!("Cannot propose this skill ({error:#}). Fix the files and run `wenlan rules status --sync`.")));
                }
                continue;
            }
            if quiet {
                if store.state.quiet.len() >= MAX_QUIET_DRAFTS {
                    continue;
                }
            } else {
                if store.state.waiting() >= MAX_AGENT_PROPOSALS * 2 {
                    blocked.insert(folder, (Code::SkillQueueFull, format!("The skill review queue is full. Review some entries with `{PENDING_SKILLS_COMMAND}`, then sync again.")));
                    continue;
                }
                blocked.insert(
                folder.clone(),
                (
                    Code::ReviewNeeded,
                    format!(
                    "Skill changes need your approval. Run `{PENDING_SKILLS_COMMAND}` to review them."
                ),
                ),
            );
            }
            let draft = Draft {
                name: name.into(),
                scope: SavedSkillScope::Tool { tool },
                base: store.state.revision(name)?,
                source: Candidate::Tool {
                    folder,
                    snapshot: current,
                    changes,
                },
                web: None,
                twin: None,
                same: Vec::new(),
            };
            let id = fingerprint(&draft)?;
            if quiet {
                store.state.quiet.insert(id.clone());
            }
            store.state.proposals.insert(id, draft);
        }
        for (name, copies) in std::mem::take(&mut own_copies) {
            match twin::settle(
                &mut store.state,
                &home_path,
                &name,
                copies,
                &mut blocked,
                &mut covered,
            )? {
                twin::Settled::Done => {}
                twin::Settled::Alone(copies) => {
                    work.extend(
                        copies
                            .into_iter()
                            .map(|copy| (copy.folder, copy.tool, true)),
                    );
                }
            }
        }
        if work.is_empty() {
            break;
        }
    }
    let held_names: BTreeSet<String> = held.keys().cloned().collect();
    if registry_read {
        twin::settle_taken_in(
            &mut store.state,
            &home_path,
            managed,
            taken_in,
            &held_names,
            &mut blocked,
            &mut covered,
        )?;
    }
    store
        .state
        .fold_same_tool_changes(&held_names, &mut covered)?;
    store.state.fold_held_copies(&held_names);
    let mut deliveries = BTreeMap::new();
    let mut unqueued = BTreeSet::new();
    store.state.queue_new_tool_deliveries(
        &home_path,
        enrolled,
        no_delivery,
        &mut blocked,
        &mut deliveries,
        &mut unqueued,
    )?;
    store.save()?;
    Ok(ToolProposals {
        deliveries,
        blocked,
        credentials,
        covered,
        unqueued,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    /// UX-SKILL-53: copies fold only when the same files may run, before and
    /// after, so a card never covers a run permission it does not show.
    #[test]
    fn ux_skill_53_the_same_change_also_allows_the_same_files_to_run() {
        let mode =
            |bits: u32| -> FileMode { serde_json::from_value(serde_json::json!(bits)).unwrap() };
        let skill = |tool, body: &str, skill_mode: u32, run_mode: u32| ManagedSkill {
            tool,
            files: BTreeMap::from([
                (
                    PathBuf::from("SKILL.md"),
                    Snapshot::File {
                        bytes: body.as_bytes().to_vec(),
                        mode: mode(skill_mode),
                    },
                ),
                (
                    PathBuf::from("run.sh"),
                    Snapshot::File {
                        bytes: b"echo hi\n".to_vec(),
                        mode: mode(run_mode),
                    },
                ),
            ]),
            directories: BTreeMap::new(),
        };
        let key = |tool, own_mode: u32, run_before: u32, run_after: u32| {
            let before = skill(tool, "old", own_mode, run_before);
            let after = skill(tool, "new", own_mode, run_after);
            let changes = ToolSkillChanges::between(&before, &after);
            same_change_key("eli5", "base", &after, changes.as_ref()).unwrap()
        };
        let claude = key(SavedSkillTool::ClaudeCode, 0o644, 0o755, 0o755);
        // Codex's own modes alone do not keep the copies apart ...
        assert_eq!(claude, key(SavedSkillTool::Codex, 0o600, 0o755, 0o755));
        if cfg!(unix) {
            // ... but a file Codex newly lets run does.
            assert_ne!(claude, key(SavedSkillTool::Codex, 0o600, 0o644, 0o755));
            assert_ne!(claude, key(SavedSkillTool::Codex, 0o600, 0o755, 0o644));
        }
        // A file one tool adds is not the same change as one the other
        // tool already had.
        let mut before = skill(SavedSkillTool::Codex, "old", 0o600, 0o755);
        before.files.remove(Path::new("run.sh"));
        let after = skill(SavedSkillTool::Codex, "new", 0o600, 0o755);
        let added = ToolSkillChanges::between(&before, &after);
        assert_ne!(
            claude,
            same_change_key("eli5", "base", &after, added.as_ref()).unwrap()
        );
    }

    fn write(home: &Path, path: &str, text: &str) -> PathBuf {
        let full = home.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(&full, text).unwrap();
        full
    }

    fn make_test_dirs(dir: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        let data = dir.path().join("data");
        let home = dir.path().join("home");
        create_test_data_directory(&data);
        fs::create_dir(&home).unwrap();
        (data, home)
    }

    fn create_test_data_directory(path: &Path) {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt as _;
            builder.mode(0o700);
        }
        builder.recursive(false).create(path).unwrap();
    }

    #[test]
    fn rulesync_skill_agent_proposal_survives_reopen_and_requires_review() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        let mut store = SkillStore::open(&data).unwrap();
        let name = "my-skill";
        let files = BTreeMap::from([(PathBuf::from("SKILL.md"), b"Some body.\n".to_vec())]);
        let proposal = store
            .state
            .propose_agent(Draft {
                name: name.into(),
                scope: SavedSkillScope::Shared,
                base: store.state.revision(name).unwrap(),
                source: Candidate::Agent {
                    agent: "codex".into(),
                    files: files.clone(),
                },
                web: None,
                twin: None,
                same: Vec::new(),
            })
            .unwrap();
        store.save().unwrap();
        assert!(approved_skill_sources(&data, "codexcli")
            .unwrap()
            .is_empty());
        assert!(fs::read_dir(&home).unwrap().next().is_none());

        let mut store = SkillStore::open(&data).unwrap();
        assert_eq!(
            store.state.proposals[&proposal.id]
                .preview(proposal.id.clone())
                .unwrap(),
            proposal
        );
        store
            .state
            .review(&home, proposal.id, SkillReviewAction::Accept, None, |_| {
                Ok(())
            })
            .unwrap();
        store.save().unwrap();
        assert_eq!(
            approved_skill_sources(&data, "codexcli").unwrap()[name],
            files
        );
        assert_eq!(
            approved_skill_sources(&data, "claudecode").unwrap()[name],
            files
        );
        let mut store = SkillStore::open(&data).unwrap();
        assert!(store.state.proposals.is_empty());
        let approved = BTreeSet::from([SavedSkillTool::ClaudeCode]);
        store
            .state
            .mark_reviewed(name, SavedSkillScope::Shared, approved.clone());
        assert!(store
            .state
            .keep_person_save(name, SavedSkillScope::Shared, files.clone()));
        assert_eq!(store.state.kept[name].shared_reviewed, approved);
        assert!(!store.state.keep_person_save(
            name,
            SavedSkillScope::Tool {
                tool: SavedSkillTool::Codex
            },
            files
        ));
        assert!(fs::read_dir(&home).unwrap().next().is_none());
    }

    #[test]
    fn rulesync_step1e_keeps_a_skill_proposal_pending_until_a_tool_is_adopted() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        let setup = Setup {
            home,
            data,
            binary: "unused".into(),
        };
        let _lock = setup.lock().unwrap();
        let mut store = SkillStore::open(&setup.data).unwrap();
        let proposal = store
            .state
            .propose_agent(Draft {
                name: "before-adoption".into(),
                scope: SavedSkillScope::Shared,
                base: store.state.revision("before-adoption").unwrap(),
                source: Candidate::Agent {
                    agent: "Codex".into(),
                    files: BTreeMap::from([("SKILL.md".into(), b"Skill instructions.\n".to_vec())]),
                },

                web: None,

                twin: None,
                same: Vec::new(),
            })
            .unwrap();
        store.save().unwrap();

        let mut store = SkillStore::open(&setup.data).unwrap();
        let preview = prepare_skill_review(
            &setup,
            &mut store,
            &proposal.id,
            None,
            |_| Ok(()),
            |_, _| panic!("there are no adopted tool paths"),
            None,
        )
        .unwrap();
        assert!(preview.preview.files.is_empty());
        assert!(preview.preview.blocked[0].contains("wenlan rules adopt"));
        let token = preview.preview.token.clone();
        assert!(accept_skill_review(&setup, store, preview, Some(&token)).is_err());
        let store = SkillStore::open(&setup.data).unwrap();
        assert!(store.state.proposals.contains_key(&proposal.id));
        assert!(store.state.kept.is_empty() && store.state.review_holds.is_empty());
    }

    #[test]
    fn rulesync_step1e_guard_keeps_an_interrupted_review_pending() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        let mut store = SkillStore::open(&data).unwrap();
        let name = "resume-review";
        let scope = SavedSkillScope::Shared;
        let files = |body: &str| BTreeMap::from([("SKILL.md".into(), body.as_bytes().to_vec())]);
        store.state.keep(
            name,
            scope,
            files("Current skill.\n"),
            SkillModes::default(),
        );
        let base = store.state.revision(name).unwrap();
        let pending = store
            .state
            .propose_agent(Draft {
                name: name.into(),
                scope,
                base: base.clone(),
                source: Candidate::Agent {
                    agent: "Codex".into(),
                    files: files("Pending review.\n"),
                },
                web: None,
                twin: None,
                same: Vec::new(),
            })
            .unwrap()
            .id;
        // A second card of this skill that does not collapse into the first:
        // a delivery for one tool.
        let other_draft = Draft {
            name: name.into(),
            scope: SavedSkillScope::Tool {
                tool: SavedSkillTool::Codex,
            },
            base,
            source: Candidate::Delivery,
            web: None,
            twin: None,
            same: Vec::new(),
        };
        let other = fingerprint(&other_draft).unwrap();
        store.state.proposals.insert(other.clone(), other_draft);
        store.state.review_holds.insert(
            name.into(),
            ReviewHold {
                proposal: pending.clone(),
                scope,
            },
        );
        store.save().unwrap();

        let mut store = SkillStore::open(&data).unwrap();
        assert!(store
            .state
            .review(
                &home,
                pending.clone(),
                SkillReviewAction::Dismiss,
                None,
                |_| Ok(())
            )
            .is_err());
        assert!(store
            .state
            .review(&home, other, SkillReviewAction::Accept, None, |_| Ok(()))
            .is_err());
        assert!(store.state.remove_kept(name).is_err());
        assert!(
            saved_skill_deliveries(&data).unwrap().names[&SavedSkillTool::Codex].contains(name)
        );

        clear_delivery_state(&data).unwrap();
        let mut store = SkillStore::open(&data).unwrap();
        assert!(store
            .state
            .review(&home, pending, SkillReviewAction::Dismiss, None, |_| Ok(()))
            .is_ok());
    }

    /// Only a restore makes the saved copy the older one: a save the tools
    /// have not got yet is still the newest text.
    #[test]
    fn ux_skill_35_only_a_restore_sets_the_saved_copy_aside() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, _home) = make_test_dirs(&scratch);
        let files = |body: &str| BTreeMap::from([("SKILL.md".into(), body.as_bytes().to_vec())]);
        let save = |body: &str| {
            let mut store = SkillStore::open(&data).unwrap();
            let state = &mut store.state;
            assert!(!state.keep_person_save("left", SavedSkillScope::Shared, files(body)));
            store.save().unwrap();
        };
        save("Second.\n");
        assert!(restored_skills(&data).unwrap().is_empty());
        clear_delivery_state(&data).unwrap();
        assert!(restored_skills(&data).unwrap().contains("left"));
        save("Third.\n");
        assert!(restored_skills(&data).unwrap().is_empty());
        clear_delivery_state(&data).unwrap();
        let mut store = SkillStore::open(&data).unwrap();
        let tools = BTreeSet::from([SavedSkillTool::Codex]);
        store
            .state
            .mark_reviewed("left", SavedSkillScope::Shared, tools);
        store.save().unwrap();
        assert!(restored_skills(&data).unwrap().is_empty());
    }

    #[test]
    fn ux_skill_50_collapse_leaves_a_skill_under_an_interrupted_review_whole() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, _home) = make_test_dirs(&scratch);
        let mut store = SkillStore::open(&data).unwrap();
        let name = "held-skill";
        let scope = SavedSkillScope::Shared;
        let files = |body: &str| BTreeMap::from([("SKILL.md".into(), body.as_bytes().to_vec())]);
        store
            .state
            .keep(name, scope, files("Current.\n"), SkillModes::default());
        let base = store.state.revision(name).unwrap();
        let draft = |agent: &str, body: &str| Draft {
            name: name.into(),
            scope,
            base: base.clone(),
            source: Candidate::Agent {
                agent: agent.into(),
                files: files(body),
            },
            web: None,
            twin: None,
            same: Vec::new(),
        };
        let held = store
            .state
            .propose_agent(draft("Codex", "Held.\n"))
            .unwrap()
            .id;
        store.state.review_holds.insert(
            name.into(),
            ReviewHold {
                proposal: held.clone(),
                scope,
            },
        );
        // A save that got in some other way (a stack from 0.23.0).
        let other = draft("Claude", "Other.\n");
        let other_id = fingerprint(&other).unwrap();
        store.state.proposals.insert(other_id.clone(), other);
        store.state.collapse_agent_drafts();
        assert!(store.state.proposals.contains_key(&held));
        assert!(store.state.proposals.contains_key(&other_id));
        assert!(store.state.parked.is_empty());
        // And a new save is refused while the hold lasts.
        let refused = store
            .state
            .propose_agent(draft("Gemini", "Third.\n"))
            .unwrap_err();
        assert!(refused.to_string().contains("middle of reviewing"));
        assert_eq!(store.state.proposals.len(), 2);
    }

    #[test]
    fn ux_skill_42_the_folder_a_skill_was_taken_in_from_is_not_a_new_skill() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        let text = "---\nname: own\n---\n\nOriginal body.\n";
        write(&home, ".claude/skills/own/SKILL.md", text);
        let collect = |held: Option<&BTreeMap<String, SkillFiles>>| {
            collect_tool_proposals_beside(
                &home,
                &data,
                &BTreeMap::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
                held,
                &TakenIn::default(),
            )
            .unwrap()
            .blocked
            .len()
        };
        let held = |bytes: &str| {
            BTreeMap::from([(
                "own".to_owned(),
                SkillFiles::from([(PathBuf::from("SKILL.md"), bytes.as_bytes().to_vec())]),
            )])
        };
        assert_eq!(collect(Some(&held(text))), 0);
        // A folder that differs from what Wenlan holds is still a question.
        assert_eq!(collect(Some(&held("Other text.\n"))), 1);
        // So is any new folder while what Wenlan holds cannot be read.
        assert_eq!(collect(None), 1);
    }

    #[test]
    fn rulesync_skill_hand_added_folder_is_a_tool_only_proposal_until_accepted() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        let file = write(&home, ".claude/skills/own/SKILL.md", "Original body.\n");
        let folder = PathBuf::from(".claude/skills/own");
        let pending = collect_tool_proposals(
            &home,
            &data,
            &BTreeMap::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
        .unwrap();
        // It stays in its tool and asks nothing; the draft is kept so the
        // person can give it to the other tools.
        assert!(pending.blocked.is_empty(), "{:?}", pending.blocked);
        let setup = Setup {
            home: home.clone(),
            data: data.clone(),
            binary: "unused".into(),
        };
        assert!(pending_skill_reviews(&setup, &BTreeSet::new())
            .unwrap()
            .is_empty());
        assert!(!has_pending_skill_reviews(&data).unwrap());
        let mut store = SkillStore::open(&data).unwrap();
        let (id, draft) = store.state.proposals.first_key_value().unwrap();
        let proposal = draft.preview(id.clone()).unwrap();
        assert_eq!(
            proposal.scope,
            SavedSkillScope::Tool {
                tool: SavedSkillTool::ClaudeCode
            }
        );
        assert_eq!(proposal.files[0].text.as_deref(), Some("Original body.\n"));

        fs::write(&file, "Changed during review.\n").unwrap();
        assert!(store
            .state
            .review(&home, proposal.id, SkillReviewAction::Accept, None, |_| Ok(
                ()
            ))
            .is_err());
        collect_tool_proposals(
            &home,
            &data,
            &BTreeMap::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
        .unwrap();
        let mut store = SkillStore::open(&data).unwrap();
        let id = store.state.proposals.first_key_value().unwrap().0.clone();
        store
            .state
            .review(&home, id, SkillReviewAction::Accept, None, |_| Ok(()))
            .unwrap();
        store.save().unwrap();
        assert!(saved_skill_deliveries(&data)
            .unwrap()
            .folders
            .contains_key(&folder));
        assert!(approved_skill_sources(&data, "codexcli")
            .unwrap()
            .is_empty());
        assert_eq!(
            approved_skill_sources(&data, "claudecode").unwrap()["own"][Path::new("SKILL.md")],
            b"Changed during review.\n"
        );
        assert!(collect_tool_proposals(
            &home,
            &data,
            &BTreeMap::new(),
            &BTreeSet::new(),
            &BTreeSet::new()
        )
        .unwrap()
        .blocked
        .is_empty());

        let mut store = SkillStore::open(&data).unwrap();
        assert_eq!(store.state.rows().unwrap()[0].skill.name, "own");
        assert!(store.state.remove_kept("own").unwrap());
        assert!(!store.state.remove_kept("own").unwrap());
        store.save().unwrap();
        assert!(approved_skill_sources(&data, "claudecode")
            .unwrap()
            .is_empty());
        assert!(saved_skill_deliveries(&data).unwrap().folders.is_empty());
        assert_eq!(fs::read(&file).unwrap(), b"Changed during review.\n");
        collect_tool_proposals(
            &home,
            &data,
            &BTreeMap::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
        .unwrap();
        assert!(SkillStore::open(&data).unwrap().state.proposals.is_empty());
    }

    #[test]
    fn rulesync_skill_new_tool_can_keep_or_share_an_edit() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        let gemini = SavedSkillTool::GeminiCli;
        let folder = PathBuf::from(".gemini/skills/own");
        let initial = "Gemini skill.\n";
        let file = write(&home, ".gemini/skills/own/SKILL.md", initial);
        for (scope, contents) in [
            (SavedSkillScope::Tool { tool: gemini }, initial),
            (SavedSkillScope::Shared, "Shared skill.\n"),
        ] {
            fs::write(&file, contents).unwrap();
            let blocked = collect_tool_proposals(
                &home,
                &data,
                &BTreeMap::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
            )
            .unwrap();
            // New, it asks nothing; an edit of what Wenlan then holds asks.
            assert_eq!(
                blocked.blocked.contains_key(&folder),
                scope == SavedSkillScope::Shared
            );
            let mut store = SkillStore::open(&data).unwrap();
            let (id, draft) = store.state.proposals.first_key_value().unwrap();
            let proposal = draft.preview(id.clone()).unwrap();
            assert_eq!(proposal.origin, SkillProposalOrigin::Tool { tool: gemini });
            assert_eq!(proposal.scope, SavedSkillScope::Tool { tool: gemini });
            store
                .state
                .review(
                    &home,
                    proposal.id,
                    SkillReviewAction::Accept,
                    Some(scope),
                    |_| Ok(()),
                )
                .unwrap();
            store.save().unwrap();
            for target in rulesync_personal::PERSONAL_TARGETS {
                let sources = approved_skill_sources(&data, target.id).unwrap();
                if target.tool == gemini || scope == SavedSkillScope::Shared {
                    assert_eq!(sources["own"][Path::new("SKILL.md")], contents.as_bytes());
                } else {
                    assert!(sources.is_empty());
                }
            }
        }
    }

    #[test]
    fn rulesync_skill_managed_asset_edit_can_be_dismissed_or_shared() {
        let scratch = tempfile::tempdir().unwrap();
        let (data, home) = make_test_dirs(&scratch);
        write(&home, ".codex/skills/own/SKILL.md", "The body.\n");
        let asset = write(
            &home,
            ".codex/skills/own/assets/notes.md",
            "The old asset.\n",
        );
        let folder = PathBuf::from(".codex/skills/own");
        let current = SkillHome::open(&home)
            .unwrap()
            .package(&folder, SavedSkillTool::Codex)
            .unwrap()
            .unwrap();
        let managed = BTreeMap::from([(folder.clone(), current)]);
        write(
            &home,
            ".codex/skills/own/scripts/.claude/.cc-writes/log",
            "Local tool state.\n",
        );
        assert!(
            collect_tool_proposals(&home, &data, &managed, &BTreeSet::new(), &BTreeSet::new())
                .unwrap()
                .blocked
                .is_empty()
        );

        fs::write(&asset, "First edit.\n").unwrap();
        let pending =
            collect_tool_proposals(&home, &data, &managed, &BTreeSet::new(), &BTreeSet::new())
                .unwrap();
        assert!(pending.blocked.contains_key(&folder));
        let mut store = SkillStore::open(&data).unwrap();
        let id = store.state.proposals.first_key_value().unwrap().0.clone();
        store
            .state
            .review(&home, id, SkillReviewAction::Dismiss, None, |_| Ok(()))
            .unwrap();
        store.save().unwrap();
        assert!(
            collect_tool_proposals(&home, &data, &managed, &BTreeSet::new(), &BTreeSet::new())
                .unwrap()
                .blocked
                .contains_key(&folder)
        );
        assert!(SkillStore::open(&data).unwrap().state.proposals.is_empty());

        fs::write(&asset, "Second edit.\n").unwrap();
        collect_tool_proposals(&home, &data, &managed, &BTreeSet::new(), &BTreeSet::new()).unwrap();
        let mut store = SkillStore::open(&data).unwrap();
        let id = store.state.proposals.first_key_value().unwrap().0.clone();
        store
            .state
            .review(
                &home,
                id,
                SkillReviewAction::Accept,
                Some(SavedSkillScope::Shared),
                |_| Ok(()),
            )
            .unwrap();
        store.save().unwrap();
        let shared = approved_skill_sources(&data, "claudecode").unwrap();
        assert_eq!(
            shared["own"][Path::new("assets/notes.md")],
            b"Second edit.\n"
        );
        assert_eq!(approved_skill_sources(&data, "codexcli").unwrap(), shared);
        assert_eq!(fs::read(&asset).unwrap(), b"Second edit.\n");
    }

    #[test]
    fn rulesync_skill_store_blobs_keep_large_packages() {
        let scratch = tempfile::tempdir().unwrap();
        let data = scratch.path().join("data");
        create_test_data_directory(&data);
        let payload = vec![u8::MAX; 8 * 1024 * 1024];
        let path = PathBuf::from("SKILL.md");
        let mut state = SkillState::default();
        state.keep(
            "large-skill",
            SavedSkillScope::Shared,
            BTreeMap::from([(path.clone(), payload.clone())]),
            SkillModes::default(),
        );
        state.approved_local.insert(
            PathBuf::from(".cursor/skills/large-skill"),
            ManagedSkill {
                tool: SavedSkillTool::Cursor,
                files: BTreeMap::from([(path, Snapshot::file(payload.clone()))]),
                directories: BTreeMap::new(),
            },
        );
        assert!(serde_json::to_vec(&state).unwrap().len() > 32 * 1024 * 1024);

        SkillStore {
            root: FileRoot::open(&data).unwrap().with_private_directories(),
            seen: Snapshot::Absent,
            state,
        }
        .save()
        .unwrap();
        assert!(fs::metadata(data.join(SKILL_STATE)).unwrap().len() < 32 * 1024 * 1024);
        assert_eq!(fs::read_dir(data.join(SKILL_BLOBS)).unwrap().count(), 1);
        let reopened = SkillStore::open(&data).unwrap();
        assert_eq!(
            reopened.state.kept["large-skill"].shared.as_ref().unwrap()[Path::new("SKILL.md")],
            payload
        );
        assert_eq!(
            reopened.state.approved_local[Path::new(".cursor/skills/large-skill")].files
                [Path::new("SKILL.md")],
            Snapshot::file(vec![u8::MAX; 8 * 1024 * 1024])
        );
    }
}
