// SPDX-License-Identifier: Apache-2.0
//! A teammate offers a change to one of the skills the team's owner shares
//! (UX-SKILL-SHARE-4), as a teammate offers a change to the team's Rules.
//!
//! An offer is the whole new copy of the skill, kept as a proposal on the
//! shared skill's page in its place's folder on the host, under the
//! member's own folder. It changes nothing until the owner accepts it as a
//! person: Accept writes it as the team's copy (a locked version by the
//! owner that names the offer), Not now writes a decision that sets it
//! aside. Only text skills may be offered, checked the same way as a share
//! (no scripts, no hidden characters, no extra settings, nothing that
//! looks like a key), within the same limits. A member's newer offer on a
//! skill replaces their earlier one still waiting there.

use wenlan_types::team::{
    TeamProjectSkillFile, TeamRulesOfferState, TeamSkillFileChange, TeamSkillHostOffer,
    TeamSkillOffer, TeamSkillOfferCode, TeamSkillOfferDecision, TeamSkillOfferReceipt,
    TeamSkillOfferRefusal, TeamSkillOwnOffer,
};

use super::*;

/// Why a skill offer (or taking one back) was refused; nothing was written.
#[derive(Debug, thiserror::Error)]
pub enum SkillOfferError {
    #[error("{}", .0.error)]
    Refused(TeamSkillOfferRefusal),
    #[error(transparent)]
    Failed(#[from] WenlanError),
}

/// The code a share's screening gives, as an offer's refusal.
pub(crate) fn screening_code(reason: &NotShareable) -> TeamSkillOfferCode {
    match reason {
        // The name is the shared skill's own; one that is not plain never
        // reaches here.
        NotShareable::BadName => TeamSkillOfferCode::NotFound,
        NotShareable::NoSkillMd => TeamSkillOfferCode::NoSkillMd,
        NotShareable::Runnable(_) => TeamSkillOfferCode::RunnableFile,
        NotShareable::NotText(_) => TeamSkillOfferCode::NotText,
        NotShareable::UnsafePath(_) => TeamSkillOfferCode::UnsafePath,
        NotShareable::HiddenText(_) => TeamSkillOfferCode::HiddenText,
        NotShareable::ExtraSettings(_) => TeamSkillOfferCode::ExtraSettings,
        NotShareable::FrontMatter => TeamSkillOfferCode::FrontMatter,
        NotShareable::LooksLikeKey => TeamSkillOfferCode::LooksLikeKey,
        NotShareable::TooLarge => TeamSkillOfferCode::TooLarge,
    }
}

/// The fixed sentence for an offer's refusal: what happened and the
/// person's own next step. It names no file, key or address.
pub fn offer_sentence(code: TeamSkillOfferCode, name: &str) -> String {
    let skill =
        if name_looks_secret(name) || name.trim().is_empty() || name.contains(char::is_control) {
            "that skill".to_string()
        } else {
            format!("\"{name}\"")
        };
    match code {
        TeamSkillOfferCode::NotFound => format!("The team shares no skill {skill} that you can read, so nothing was sent. Check the skill's name against the team's skills you receive."),
        TeamSkillOfferCode::Stale => format!("The team's copy of {skill} changed since you received it, so your change was not sent. Make your change on the team's copy as it is now, then offer it again."),
        TeamSkillOfferCode::SameText => format!("Your copy of {skill} is already the team's copy, so there is nothing to offer. Change it, then offer it again."),
        TeamSkillOfferCode::Unreadable => format!("Part of the team's copy of {skill} is not on the team server yet, so nothing was sent. Try again in a minute."),
        TeamSkillOfferCode::PlaceFull => format!("With your change, the team's skills there would hold more text than they may, so {skill} was not sent. Make it shorter, then offer it again."),
        TeamSkillOfferCode::NoCopy => format!("This computer has no changed copy of {skill} to offer, so nothing was sent. Change the skill in your AI tool's skills folder, or name the folder that holds your copy, then offer it again."),
        TeamSkillOfferCode::CopiesDiffer => format!("Your AI tools hold different changed copies of {skill}, so nothing was sent. Make them the same, or name the folder that holds the copy to offer, then offer it again."),
        TeamSkillOfferCode::NoSkillMd => format!("Your copy of {skill} has no SKILL.md, so nothing was sent. Put the skill's SKILL.md back, then offer it again."),
        TeamSkillOfferCode::RunnableFile => format!("Your copy of {skill} has a file that can run, so nothing was sent. Only text skills (.md and .txt files) can be offered; take that file out, then offer it again."),
        TeamSkillOfferCode::NotText => format!("Your copy of {skill} has a file that is not .md or .txt text, so nothing was sent. Take that file out, then offer it again."),
        TeamSkillOfferCode::UnsafePath => format!("Your copy of {skill} has a file whose path is not safe to copy, so nothing was sent. Keep every file inside the skill's folder, with plain names, then offer it again."),
        TeamSkillOfferCode::HiddenText => format!("Your copy of {skill} has characters a reader cannot see, so nothing was sent. Take them out, then offer it again."),
        TeamSkillOfferCode::ExtraSettings => format!("Your copy of {skill} sets more than its name and description in SKILL.md, so nothing was sent. Take the extra settings out of SKILL.md, then offer it again."),
        TeamSkillOfferCode::FrontMatter => format!("The SKILL.md of your copy of {skill} needs front matter with its name and a description, so nothing was sent. Add them, then offer it again."),
        TeamSkillOfferCode::LooksLikeKey => format!("Your copy of {skill} has a line that looks like a password or key, so nothing was sent. Take that line out, then offer it again."),
        TeamSkillOfferCode::TooLarge => format!("Your copy of {skill} is larger than a shared skill may be (at most 32 files, 64 KB a file and 512 KB in all), so nothing was sent. Make it smaller, then offer it again."),
    }
}

fn refusal(code: TeamSkillOfferCode, name: &str, current: Option<String>) -> SkillOfferError {
    SkillOfferError::Refused(TeamSkillOfferRefusal {
        code,
        error: offer_sentence(code, name),
        current_revision: current.filter(|_| code == TeamSkillOfferCode::Stale),
    })
}

/// The files of an offer, by path, as a share reads a person's skill.
pub fn offered_files(files: &[TeamProjectSkillFile]) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .map(|file| (file.path.clone(), file.text.clone().into_bytes()))
        .collect()
}

/// Checks a copy of skill `name` the way a share does: the copy a team may
/// receive, or the code of why not.
pub fn screen(
    name: &str,
    files: &BTreeMap<String, Vec<u8>>,
) -> Result<TeamProjectSkill, TeamSkillOfferCode> {
    project_sync::shareable(name, files).map_err(|reason| screening_code(&reason))
}

/// The place (store key and folder) where `name` is shared, when `reader`
/// may read it.
fn readable_place(
    file: &TeamFile,
    settings_path: &Path,
    reader: &team_library::Reader,
    name: &str,
) -> Option<(String, PathBuf)> {
    let root = skills_root(file, settings_path)?;
    let key = shared_place(&root, name)?;
    let space_id = (key != SPACE).then_some(key.as_str());
    reader
        .can_read(space_id)
        .then(|| (key.clone(), root.join(&key)))
}

/// Whether `proposal` is a skill offer as this module writes them: a
/// proposal on the page `id`, by a member as a person or their AI tool, on
/// a version of the page, holding a copy of skill `name` in the shared
/// form, read back exactly as written.
fn check_offer(proposal: &version::PageVersion, id: &str) -> Option<TeamProjectSkill> {
    let meta = &proposal.meta;
    if proposal.page.id.as_deref() != Some(id)
        || proposal.page.title != SKILL_TITLE
        || !meta.proposal
        || !meta.locked
        || meta.decides.is_some()
        || meta.archived
        || !matches!(
            meta.author.kind,
            version::AuthorKind::Person | version::AuthorKind::Ai
        )
        || !meta.parent.as_deref().is_some_and(is_sha)
        || !crate::member_view::MemberSnapshot::approved_rules_match(proposal)
    {
        return None;
    }
    let skill: TeamProjectSkill = serde_json::from_str(&proposal.page.body).ok()?;
    let key_page = id.strip_prefix(SKILL_ID_PREFIX)?;
    // The page id ends with the name's digest: the copy is of this skill.
    if !key_page.ends_with(&version::sha256_hex(skill.name.as_bytes())[..32]) {
        return None;
    }
    project_sync::validate_one(&skill).ok()?;
    Some(skill)
}

/// `member`'s offers on page `id` (by them or their AI tool) still waiting
/// for a decision.
fn open_offers<'a>(
    history: &'a version::FolderRead,
    id: &'a str,
    member: &'a str,
) -> impl Iterator<Item = &'a version::PageVersion> + 'a {
    history
        .proposals
        .get(id)
        .into_iter()
        .flatten()
        .filter(move |proposal| {
            offered_by(proposal, member) && !already_decided(history, id, &proposal.sha)
        })
}

/// Removes `member`'s offer file `sha` on page `id`; the caller holds the
/// place's lock.
fn remove_offer_file(folder: &Path, id: &str, member: &str, sha: &str) -> Result<(), WenlanError> {
    if !version::is_safe_id(member) || !version::is_safe_id(id) || !is_sha(sha) {
        return Err(validation("invalid team skill offer"));
    }
    let path = folder
        .join(version::MEMBERS_DIR)
        .join(member)
        .join(version::PROPOSALS_DIR)
        .join(id)
        .join(version::version_file_name(sha));
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(WenlanError::Conflict(
            "the team skill offer is not where it was written".into(),
        )),
        Err(error) => Err(error.into()),
    }
}

/// The text of every other live skill in the place, together.
fn others_bytes(folder: &Path, key: &str, name: &str) -> usize {
    live_skills(folder, key)
        .iter()
        .filter(|(other, _)| other.as_str() != name)
        .map(|(_, (read, _))| read.page.body.len())
        .sum()
}

/// Call only for a member the team listener authenticated, with their
/// team-library `reader`. Records `offer` as a new copy of a skill the
/// owner shares in a place the member may read (read access is enough),
/// waiting for the owner's decision. A skill that is not shared and one in
/// a place the member may not read are refused alike. `kind` is who made
/// it: the member, or their AI tool. A newer offer by the member on the
/// same skill replaces their earlier one still waiting there; the same
/// offer again answers the same id.
pub fn member_skill_offer(
    settings_path: &Path,
    reader: &team_library::Reader,
    offer: &TeamSkillOffer,
    kind: version::AuthorKind,
) -> Result<TeamSkillOfferReceipt, SkillOfferError> {
    let name = offer.name.as_str();
    let member = reader.actor();
    let not_found = || refusal(TeamSkillOfferCode::NotFound, name, None);
    if name_looks_secret(name) {
        return Err(not_found());
    }
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let (key, folder) = readable_place(&file, settings_path, reader, name).ok_or_else(not_found)?;
    let _lock = lock_place(&folder)?;
    let id = skill_page_id(&key, name);
    let (head, skipped) = page_head(&folder, &id)?;
    if skipped > 0 {
        return Err(refusal(TeamSkillOfferCode::Unreadable, name, None));
    }
    let head = head
        .filter(|head| !head.meta.archived)
        .ok_or_else(not_found)?;
    if offer.base.as_deref() != Some(head.sha.as_str()) {
        return Err(refusal(
            TeamSkillOfferCode::Stale,
            name,
            Some(head.sha.clone()),
        ));
    }
    let skill =
        screen(name, &offered_files(&offer.files)).map_err(|code| refusal(code, name, None))?;
    let body = serde_json::to_string(&skill).map_err(WenlanError::from)?;
    if body == head.page.body {
        return Err(refusal(TeamSkillOfferCode::SameText, name, None));
    }
    if others_bytes(&folder, &key, name) + body.len() > project_sync::MAX_SHARED_BYTES {
        return Err(refusal(TeamSkillOfferCode::PlaceFull, name, None));
    }
    let sha = write_offer(&folder, &id, member, kind, &head.sha, &body)?;
    // The newer offer replaces the member's earlier ones still waiting on
    // this skill.
    let history = version::read_page(&folder, &id);
    let earlier: Vec<String> = open_offers(&history, &id, member)
        .filter(|earlier| earlier.sha != sha)
        .map(|earlier| earlier.sha.clone())
        .collect();
    for earlier in earlier {
        remove_offer_file(&folder, &id, member, &earlier)?;
    }
    let space = place_names(&file, settings_path)?
        .remove(&key)
        .unwrap_or_default();
    Ok(TeamSkillOfferReceipt {
        id: sha,
        name: name.to_string(),
        space,
    })
}

/// Writes one offer on page `id`; the same copy by the same member on the
/// same version, still waiting, answers the earlier one's id. One the
/// owner already set aside is offered afresh, so the owner sees it again.
fn write_offer(
    folder: &Path,
    id: &str,
    member: &str,
    kind: version::AuthorKind,
    parent: &str,
    body: &str,
) -> Result<String, WenlanError> {
    let mut page = PageFile::new(SKILL_TITLE, body);
    page.id = Some(id.to_string());
    let mut meta = metadata(body, Some(parent.to_string()), member, kind, &now());
    meta.proposal = true;
    let text = version::render(&page, &meta);
    let name = version::version_file_name(&version::sha256_hex(text.as_bytes()));
    let offer = version::parse(&name, text.as_bytes())?;
    if check_offer(&offer, id).is_none() {
        return Err(validation("invalid team skill offer"));
    }
    let history = version::read_page(folder, id);
    if let Some(existing) = history.proposals.get(id).into_iter().flatten().find(|old| {
        old.meta.author == offer.meta.author
            && old.meta.parent == offer.meta.parent
            && old.meta.body_digest == offer.meta.body_digest
            && !already_decided(&history, id, &old.sha)
    }) {
        return Ok(existing.sha.clone());
    }
    version::write_file(folder, member, version::PROPOSALS_DIR, id, &text).map(|(sha, _)| sha)
}

/// Call only for a member the team listener authenticated, with their
/// team-library `reader`. Takes back the member's own skill offer `id` that
/// still waits for a decision, in a place they may read. Another member's
/// offer, a decided one and an unknown id are refused alike.
pub fn member_withdraw_skill_offer(
    settings_path: &Path,
    reader: &team_library::Reader,
    id: &str,
) -> Result<TeamSkillOfferReceipt, SkillOfferError> {
    let not_found = || {
        SkillOfferError::Refused(TeamSkillOfferRefusal {
            code: TeamSkillOfferCode::NotFound,
            error: "You have no skill offer with that ID waiting for a decision, so nothing changed. Check the ID against your offers, then try again.".to_string(),
            current_revision: None,
        })
    };
    if !is_sha(id) {
        return Err(not_found());
    }
    let member = reader.actor();
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let Some(root) = skills_root(&file, settings_path) else {
        return Err(not_found());
    };
    for (key, folder) in version::sub_dirs(&root) {
        if !reader.can_read((key != SPACE).then_some(key.as_str())) {
            continue;
        }
        let _lock = lock_place(&folder)?;
        let history = version::read_folder(&folder);
        for (page, proposals) in &history.proposals {
            let Some(offer) = proposals.iter().find(|offer| offer.sha == id) else {
                continue;
            };
            let Some(skill) = check_offer(offer, page) else {
                continue;
            };
            if !open_offers(&history, page, member).any(|offer| offer.sha == id) {
                return Err(not_found());
            }
            remove_offer_file(&folder, page, member, id)?;
            let space = place_names(&file, settings_path)?
                .remove(&key)
                .unwrap_or_default();
            return Ok(TeamSkillOfferReceipt {
                id: id.to_string(),
                name: skill.name,
                space,
            });
        }
    }
    Err(not_found())
}

/// `member`'s own skill offers in the places `reader` may read, and where
/// each stands, for the member's Rules answer. The caller holds the team's
/// authority lock.
pub(crate) fn own_skill_offers(
    file: &TeamFile,
    settings_path: &Path,
    reader: &team_library::Reader,
) -> Vec<TeamSkillOwnOffer> {
    let member = reader.actor();
    let Some(root) = skills_root(file, settings_path) else {
        return Vec::new();
    };
    let names = place_names(file, settings_path).unwrap_or_default();
    let mut own = Vec::new();
    for (key, folder) in version::sub_dirs(&root) {
        if !reader.can_read((key != SPACE).then_some(key.as_str())) {
            continue;
        }
        let Some(space) = names.get(&key) else {
            continue;
        };
        let history = version::read_folder(&folder);
        for (page, proposals) in &history.proposals {
            let decided = decisions_for(&history, page, member);
            let head = history
                .pages
                .get(page)
                .and_then(|versions| version::head(versions))
                .filter(|head| head.leaves.len() == 1)
                .map(|head| head.winner)
                .filter(|head| !head.meta.archived);
            for proposal in proposals.iter().filter(|offer| offered_by(offer, member)) {
                let Some(skill) = check_offer(proposal, page) else {
                    continue;
                };
                let state = match decided.get(&proposal.sha) {
                    Some(true) => TeamRulesOfferState::Accepted,
                    Some(false) => TeamRulesOfferState::NotNow,
                    None if proposal.meta.parent.as_deref()
                        == head.map(|head| head.sha.as_str()) =>
                    {
                        TeamRulesOfferState::Open
                    }
                    None => TeamRulesOfferState::Stale,
                };
                own.push(TeamSkillOwnOffer {
                    id: proposal.sha.clone(),
                    name: skill.name,
                    space: space.clone(),
                    offered_at: proposal.meta.ts.clone(),
                    state,
                });
            }
        }
    }
    own.sort_by(|a, b| (&a.offered_at, &a.id).cmp(&(&b.offered_at, &b.id)));
    own
}

/// Each file that differs from `before` to `after`, by path.
pub fn file_changes(
    before: &[TeamProjectSkillFile],
    after: &[TeamProjectSkillFile],
) -> Vec<TeamSkillFileChange> {
    let before: BTreeMap<&str, &str> = before
        .iter()
        .map(|file| (file.path.as_str(), file.text.as_str()))
        .collect();
    let after: BTreeMap<&str, &str> = after
        .iter()
        .map(|file| (file.path.as_str(), file.text.as_str()))
        .collect();
    let paths: BTreeSet<&str> = before.keys().chain(after.keys()).copied().collect();
    paths
        .into_iter()
        .filter_map(|path| {
            let old = before.get(path).copied().unwrap_or_default();
            let new = after.get(path).copied().unwrap_or_default();
            (old != new).then(|| TeamSkillFileChange {
                path: path.to_string(),
                before: old.to_string(),
                after: new.to_string(),
            })
        })
        .collect()
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Every skill offer waiting for the owner's decision, oldest
/// first, with what it changes.
pub fn host_skill_offers(settings_path: &Path) -> Result<Vec<TeamSkillHostOffer>, ReviewError> {
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let owner = host_owner(&file)?;
    let Some(root) = skills_root(&file, settings_path) else {
        return Ok(Vec::new());
    };
    let names = place_names(&file, settings_path)?;
    let mut all = Vec::new();
    for (key, folder) in version::sub_dirs(&root) {
        let Some(space) = names.get(&key) else {
            continue;
        };
        let history = version::read_folder(&folder);
        for (page, proposals) in &history.proposals {
            // The team's copy now: a page whose head cannot be read safely,
            // or that is no longer shared, makes every offer on it stale.
            let head = history
                .pages
                .get(page)
                .and_then(|versions| version::head(versions))
                .filter(|head| head.leaves.len() == 1)
                .map(|head| head.winner)
                .filter(|head| check_skill_version(head, page).is_ok() && !head.meta.archived);
            let current = head.and_then(|head| skill_of(head, &key).ok());
            for proposal in proposals {
                if already_decided(&history, page, &proposal.sha) {
                    continue;
                }
                let Some(skill) = check_offer(proposal, page) else {
                    continue;
                };
                let author = &proposal.meta.author;
                // A skill no longer shared has no copy to compare with.
                let not_shared = current.is_none();
                all.push(TeamSkillHostOffer {
                    id: proposal.sha.clone(),
                    name: skill.name.clone(),
                    space: space.clone(),
                    author_name: file
                        .members
                        .iter()
                        .find(|member| member.id == author.member)
                        .map(|member| member.name.clone()),
                    by_ai_tool: author.kind == version::AuthorKind::Ai,
                    by_owner: author.kind == version::AuthorKind::Person
                        && author.member == owner.id,
                    stale: not_shared
                        || head.map(|head| head.sha.as_str()) != proposal.meta.parent.as_deref(),
                    not_shared,
                    offered_at: proposal.meta.ts.clone(),
                    changes: current
                        .as_ref()
                        .map(|current| file_changes(&current.files, &skill.files))
                        .unwrap_or_default(),
                });
            }
        }
    }
    all.sort_by(|a, b| (&a.offered_at, &a.id).cmp(&(&b.offered_at, &b.id)));
    Ok(all)
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Accepts the skill offer `id` (its copy becomes the team's) or
/// sets it aside (Not now). An offer made on a copy the team has since
/// changed, or on a skill no longer shared, cannot be accepted.
pub fn host_decide_skill_offer(
    settings_path: &Path,
    id: &str,
    accept: bool,
) -> Result<TeamSkillOfferDecision, SkillShareError> {
    let not_found = || SkillShareError::from(WenlanError::NotFound("team skill offer".into()));
    if !is_sha(id) {
        return Err(not_found());
    }
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let owner = host_owner(&file)?;
    let root = skills_root(&file, settings_path).ok_or_else(not_found)?;
    let names = place_names(&file, settings_path)?;
    for (key, folder) in version::sub_dirs(&root) {
        let _lock = lock_place(&folder)?;
        let history = version::read_folder(&folder);
        let Some((page, offer)) = history.proposals.iter().find_map(|(page, proposals)| {
            proposals
                .iter()
                .find(|offer| offer.sha == id)
                .map(|offer| (page.clone(), offer.clone()))
        }) else {
            continue;
        };
        let skill = check_offer(&offer, &page).ok_or_else(not_found)?;
        let space = names.get(&key).cloned().unwrap_or_default();
        if already_decided(&history, &page, id) {
            return Err(
                WenlanError::Conflict("this skill offer was already decided".into()).into(),
            );
        }
        if accept {
            let (head, skipped) = page_head(&folder, &page)?;
            if skipped > 0 {
                return Err(refused(SkillRefusal::Unreadable, &skill.name, &space));
            }
            let head = head
                .filter(|head| !head.meta.archived)
                .ok_or_else(|| refused(SkillRefusal::NotShared, &skill.name, &space))?;
            if offer.meta.parent.as_deref() != Some(head.sha.as_str()) {
                return Err(WenlanError::Conflict(
                    "the team's copy of this skill changed after this offer; set it aside and ask for it again on the new copy".into(),
                )
                .into());
            }
            if others_bytes(&folder, &key, &skill.name) + offer.page.body.len()
                > project_sync::MAX_SHARED_BYTES
            {
                return Err(refused(SkillRefusal::PlaceFull, &skill.name, &space));
            }
            let mut accepted = PageFile::new(SKILL_TITLE, &offer.page.body);
            accepted.id = Some(page.clone());
            accepted.other.insert(
                serde_yaml::Value::String(ACCEPTS.into()),
                serde_yaml::Value::String(id.to_string()),
            );
            let meta = metadata(
                &offer.page.body,
                Some(head.sha.clone()),
                &owner.id,
                version::AuthorKind::Person,
                &now(),
            );
            version::write_version(
                &folder,
                &owner.id,
                &page,
                &version::render(&accepted, &meta),
            )?;
        } else {
            let mut aside = PageFile::new(SKILL_TITLE, "");
            aside.id = Some(page.clone());
            let mut meta = metadata("", None, &owner.id, version::AuthorKind::Person, &now());
            meta.decides = Some(version::Decides {
                proposal: id.to_string(),
                accepted: false,
            });
            version::write_file(
                &folder,
                &owner.id,
                version::file_kind(&meta),
                &page,
                &version::render(&aside, &meta),
            )?;
        }
        return Ok(TeamSkillOfferDecision {
            name: skill.name,
            space,
            accepted: accept,
        });
    }
    Err(not_found())
}
