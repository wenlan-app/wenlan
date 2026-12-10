// SPDX-License-Identifier: Apache-2.0
//! Skills the owner of the team this computer hosts shares with the team
//! (UX-SKILL-SHARE-1). They are kept beside the team's Rules, in the team's
//! folder on the host: `skills/<everyone|team Space id>/`, one page per
//! shared skill whose text is the skill (its files, as JSON). Every version
//! is written by the owner as a person and locked, as approved Rules are;
//! stopping a share writes an archived version, which members read as
//! gone. A skill is shared in one place at a time.
//!
//! Only text skills are shared: `.md` and `.txt` files, nothing that can
//! run, nothing that looks like a key, and a `SKILL.md` that sets only its
//! name and description. A skill that is not is refused with the reason;
//! nothing is ever taken out of it to make it fit.
//!
//! Beside the team file, `team-skills-shared.json` keeps, for each shared
//! skill, where it is shared and a digest of the owner's own copy as it was
//! shared. An edit the owner makes through Wenlan shares the new copy
//! ([`follow_person_edit`]); a copy that changed any other way (in an AI
//! tool's folder) is listed as changed since it was shared, and the team's
//! copy waits for the owner to share it again.

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};
use wenlan_types::held_skills::HeldSkillScope;
use wenlan_types::rulesync_skill::PENDING_SKILLS_COMMAND;
use wenlan_types::team::{TeamProjectSkill, TeamSharedSkill, TeamSkillTeammateChange};

use super::*;
use crate::skill_registry::project_sync::{self, NotShareable};

/// The title of every shared-skill page.
const SKILL_TITLE: &str = "Skill";
/// The start of every shared-skill page id.
pub(crate) const SKILL_ID_PREFIX: &str = "team-skill-";
/// The owner's record of what was shared, beside the team file.
pub const SHARED_BOOK: &str = "team-skills-shared.json";

/// The person's own copy of a skill, as the person's skills list holds it.
#[derive(Debug, Clone)]
pub struct HeldSkill {
    pub scope: HeldSkillScope,
    /// What gives it to all the person's AI tools, for a refusal to name.
    pub to_all_tools: ToAllTools,
    /// Every file, by its path in the skill's folder.
    pub files: BTreeMap<String, Vec<u8>>,
}

impl HeldSkill {
    /// A digest of the files, to tell whether the copy changed.
    pub fn digest(&self) -> String {
        held_digest(&self.files)
    }
}

/// What gives a skill kept for some AI tools to all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToAllTools {
    /// `wenlan rules share`, for a skill an AI tool had.
    RulesShare,
    /// These tools (by name) already hold another skill or folder of that
    /// name, which `wenlan rules share` leaves alone, so it passes the skill
    /// over. `kept_apart`: the setup leaves that path as it is (it took a
    /// copy in there, left it alone, keeps a restore copy, or it is a link
    /// or can't be read), so removing it by hand does not help or is not
    /// safe; saving the one to share for all tools does.
    OwnCopy {
        tools: Vec<String>,
        kept_apart: bool,
    },
    /// Saving it again without `--tool`, for one with a copy saved in
    /// Wenlan: `wenlan rules share` passes those over.
    SaveAgain,
    /// Finishing its skill review that was cut off; until then it can't be
    /// saved or given to more tools.
    FinishReview,
}

/// A digest of a skill's files, by path and bytes.
pub fn held_digest(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut hasher = Sha256::new();
    for (path, bytes) in files {
        hasher.update((path.len() as u64).to_le_bytes());
        hasher.update(path.as_bytes());
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(bytes);
    }
    format!("{:x}", hasher.finalize())
}

/// Why a share or a stop was refused; nothing was written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SkillRefusal {
    /// The person holds no skill of that name.
    NotYours,
    /// The person keeps the skill for some AI tools only; `step` gives it
    /// to all of them.
    OneTool {
        tools: Vec<String>,
        step: ToAllTools,
    },
    /// The person keeps the skill for one Space only.
    OneSpace,
    /// The skill is not one a team may receive.
    NotShareable(NotShareableReason),
    /// The place is not the team-wide place or a team Space.
    NotTeamSpace,
    /// The skill is shared in another place already.
    SharedElsewhere(String),
    /// The skill is not shared anywhere.
    NotShared,
    /// The place has as many skills, or as much text, as it may hold.
    PlaceFull,
    /// A version of the skill cannot be read yet (still arriving).
    Unreadable,
    /// The team's copy holds a teammate's change the owner accepted, and
    /// the share did not say to replace it.
    TeammateChange,
}

/// [`NotShareable`], as the share refusal carries it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotShareableReason {
    BadName,
    NoSkillMd,
    Runnable(String),
    NotText(String),
    UnsafePath(String),
    HiddenText(String),
    ExtraSettings(Vec<String>),
    FrontMatter,
    LooksLikeKey,
    TooLarge,
}

impl From<NotShareable> for NotShareableReason {
    fn from(reason: NotShareable) -> Self {
        match reason {
            NotShareable::BadName => Self::BadName,
            NotShareable::NoSkillMd => Self::NoSkillMd,
            NotShareable::Runnable(path) => Self::Runnable(path),
            NotShareable::NotText(path) => Self::NotText(path),
            NotShareable::UnsafePath(path) => Self::UnsafePath(path),
            NotShareable::HiddenText(path) => Self::HiddenText(path),
            NotShareable::ExtraSettings(keys) => Self::ExtraSettings(keys),
            NotShareable::FrontMatter => Self::FrontMatter,
            NotShareable::LooksLikeKey => Self::LooksLikeKey,
            NotShareable::TooLarge => Self::TooLarge,
        }
    }
}

impl SkillRefusal {
    /// The stable name a screen keys its own wording on.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotYours => "not_your_skill",
            Self::OneTool { .. } => "one_tool_only",
            Self::OneSpace => "one_space_only",
            Self::NotShareable(reason) => match reason {
                NotShareableReason::BadName => "bad_name",
                NotShareableReason::NoSkillMd => "no_skill_md",
                NotShareableReason::Runnable(_) => "runnable_file",
                NotShareableReason::NotText(_) => "not_text",
                NotShareableReason::UnsafePath(_) => "unsafe_path",
                NotShareableReason::HiddenText(_) => "hidden_text",
                NotShareableReason::ExtraSettings(_) => "extra_settings",
                NotShareableReason::FrontMatter => "front_matter",
                NotShareableReason::LooksLikeKey => "looks_like_key",
                NotShareableReason::TooLarge => "too_large",
            },
            Self::NotTeamSpace => "not_team_space",
            Self::SharedElsewhere(_) => "shared_elsewhere",
            Self::NotShared => "not_shared",
            Self::PlaceFull => "place_full",
            Self::Unreadable => "unreadable",
            Self::TeammateChange => "teammate_change",
        }
    }

    /// Whether the refusal is about the team's copy rather than the request.
    pub fn is_conflict(&self) -> bool {
        matches!(
            self,
            Self::SharedElsewhere(_)
                | Self::NotShared
                | Self::PlaceFull
                | Self::Unreadable
                | Self::TeammateChange
        )
    }

    /// What the person reads: what happened and what to do next.
    pub fn sentence(&self, name: &str, space: &str) -> String {
        let skill = if name_looks_secret(name) {
            "That skill".to_string()
        } else {
            format!("\"{name}\"")
        };
        let shown = |path: &str| {
            if name_looks_secret(path) {
                "one of its files".to_string()
            } else {
                path.to_string()
            }
        };
        match self {
            Self::NotYours => format!(
                "{skill} is not one of your skills. See your skills with `wenlan skills list`."
            ),
            Self::OneTool { tools, step } => {
                let tools = if tools.is_empty() { "one AI tool".to_string() } else { tools.join(" and ") };
                let named = if name_looks_secret(name) { "<name>" } else { name };
                let step = match step {
                    ToAllTools::RulesShare => "Run `wenlan rules share` to give it to all your AI tools (it shows what it copies and asks first)".to_string(),
                    ToAllTools::OwnCopy { tools, kept_apart } => {
                        let (holders, has, folder) = match tools.as_slice() {
                            [one] => (one.clone(), "has", format!("{one}'s skills folder")),
                            _ => (
                                tools.join(" and "),
                                "each have",
                                "those tools' skills folders".to_string(),
                            ),
                        };
                        if *kept_apart {
                            format!(
                                "Wenlan leaves what {holders} {has} under that name as it is, so `wenlan rules share` passes it over. Save the copy to share for all your AI tools with `wenlan skills save {named}` and no `--tool` (`wenlan skills save --help` says what it needs)"
                            )
                        } else {
                            format!(
                                "{holders} already {has} another skill or folder of that name, so `wenlan rules share` passes it over. Remove or rename the one in {folder}, run `wenlan rules share`"
                            )
                        }
                    }
                    ToAllTools::SaveAgain => format!(
                        "Save it again for all your AI tools with `wenlan skills save {named}` and no `--tool` (`wenlan skills save --help` says what it needs)"
                    ),
                    ToAllTools::FinishReview => format!(
                        "Finish its interrupted review in `{PENDING_SKILLS_COMMAND}` first and, if it is still kept for some AI tools only, save it for all of them with `wenlan skills save {named}` and no `--tool`"
                    ),
                };
                format!("{skill} is kept for {tools} only, so it is not shared. {step}, then share it.")
            }
            Self::OneSpace => format!(
                "{skill} is kept for one Space only, so it is not shared. Use it in every Space first, then share it."
            ),
            Self::NotShareable(reason) => match reason {
                NotShareableReason::BadName => {
                    "That skill's name is not a plain folder name, so it is not shared. Rename the skill, then share it.".to_string()
                }
                NotShareableReason::NoSkillMd => {
                    format!("{skill} has no SKILL.md, so it is not shared.")
                }
                NotShareableReason::Runnable(path) => format!(
                    "{skill} has a file that can run ({}), so it is not shared. Only text skills (.md and .txt files) can be shared.",
                    shown(path)
                ),
                NotShareableReason::NotText(path) => format!(
                    "{skill} has a file that is not .md or .txt text ({}), so it is not shared. Only text skills can be shared.",
                    shown(path)
                ),
                NotShareableReason::UnsafePath(path) => format!(
                    "{skill} has a file whose path is not safe to copy ({}), so it is not shared. Keep every file inside the skill's folder, with plain names, then share it.",
                    shown(path)
                ),
                NotShareableReason::HiddenText(path) => format!(
                    "{skill} has characters a reader cannot see in {}, so it is not shared. Take them out, then share it.",
                    shown(path)
                ),
                NotShareableReason::ExtraSettings(keys) => {
                    let keys: Vec<&str> = keys
                        .iter()
                        .map(String::as_str)
                        .filter(|key| !name_looks_secret(key))
                        .collect();
                    format!(
                        "{skill} sets more than its name and description in SKILL.md{}, so it is not shared. Skills with extra settings cannot be shared yet; take them out of SKILL.md, then share it.",
                        if keys.is_empty() { String::new() } else { format!(" ({})", keys.join(", ")) }
                    )
                }
                NotShareableReason::FrontMatter => format!(
                    "{skill}'s SKILL.md needs front matter with its name and a description, so it is not shared."
                ),
                NotShareableReason::LooksLikeKey => {
                    "That skill holds a line that looks like a password or key, so it is not shared.".to_string()
                }
                NotShareableReason::TooLarge => format!(
                    "{skill} is larger than a shared skill may be (at most 32 files, 64 KB a file and 512 KB in all), so it is not shared."
                ),
            },
            Self::NotTeamSpace => {
                if name_looks_secret(space) {
                    "That name is not a team Space.".to_string()
                } else {
                    format!("\"{space}\" is not a team Space.")
                }
            }
            Self::SharedElsewhere(place) => format!(
                "{skill} is already shared with the team {}. Stop sharing it there first: `wenlan team skills unshare {name}`.",
                place_words(place)
            ),
            Self::NotShared => format!("{skill} is not shared with the team."),
            Self::PlaceFull => format!(
                "The team's skills {} are full (at most 32 skills and 512 KB), so {skill} is not shared. Stop sharing another skill there first.",
                place_words(space)
            ),
            Self::Unreadable => format!(
                "Part of the team's copy of {skill} is not on this computer yet (it may still be downloading), so nothing was changed. Try again once it has arrived."
            ),
            Self::TeammateChange => format!(
                "The team's copy of {skill} has a teammate's change you accepted, so it was not replaced. To replace it with your own copy, share it again from your own terminal and answer yes when asked: `wenlan team skills share {name} {}`.",
                if space == SPACE { "--everywhere".to_string() } else { format!("--space \"{space}\"") }
            ),
        }
    }
}

/// "everywhere", or "in" and the Space's name.
fn place_words(space: &str) -> String {
    if space == SPACE {
        "everywhere".to_string()
    } else if name_looks_secret(space) {
        "in that Space".to_string()
    } else {
        format!("in \"{space}\"")
    }
}

#[derive(Debug, thiserror::Error)]
pub enum SkillShareError {
    #[error("{message}")]
    Refused {
        refusal: SkillRefusal,
        message: String,
    },
    #[error(transparent)]
    Review(#[from] ReviewError),
}

impl From<WenlanError> for SkillShareError {
    fn from(error: WenlanError) -> Self {
        Self::Review(error.into())
    }
}

fn refused(refusal: SkillRefusal, name: &str, space: &str) -> SkillShareError {
    SkillShareError::Refused {
        message: refusal.sentence(name, space),
        refusal,
    }
}

/// What a share or a stop did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillShared {
    pub name: String,
    pub space: String,
    /// `shared`, `updated`, `unchanged` or `stopped`.
    pub outcome: &'static str,
}

/// One skill the owner shares, as the host lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostSharedSkill {
    pub name: String,
    pub space: String,
    pub revision: String,
    pub approved_at: Option<String>,
    /// The digest of the owner's own copy when it was last shared, when
    /// this computer recorded one.
    pub person_digest: Option<String>,
    /// The team's copy is a teammate's change the owner accepted, not
    /// replaced by the owner's own copy since.
    pub teammate_change: Option<TeamSkillTeammateChange>,
}

/// Whose accepted change the team's copy `head` of page `id` in `folder`
/// holds, while the owner has not shared their own copy since (`shared`:
/// the team version the owner's record says they shared last). The
/// owner's own accepted change is not a teammate's.
fn teammate_change(
    file: &TeamFile,
    folder: &Path,
    id: &str,
    head: &version::PageVersion,
    shared: Option<&str>,
) -> Option<TeamSkillTeammateChange> {
    if shared == Some(head.sha.as_str()) {
        return None;
    }
    let accepted = super::approved_proposal(head)?;
    let history = version::read_page(folder, id);
    let offer = history
        .proposals
        .get(id)
        .into_iter()
        .flatten()
        .find(|offer| offer.sha == accepted);
    let author = offer.map(|offer| &offer.meta.author);
    let owner = host_owner(file).ok().map(|owner| owner.id);
    if author.is_some_and(|author| {
        author.kind == version::AuthorKind::Person && Some(&author.member) == owner.as_ref()
    }) {
        return None;
    }
    Some(TeamSkillTeammateChange {
        author_name: author.and_then(|author| {
            file.members
                .iter()
                .find(|member| member.id == author.member)
                .map(|member| member.name.clone())
        }),
        by_ai_tool: author.is_some_and(|author| author.kind == version::AuthorKind::Ai),
        accepted_at: head.meta.ts.clone(),
    })
}

// ── The owner's record of what was shared ──────────────────────────────

#[derive(Debug, Default, Serialize, Deserialize)]
struct SharedBook {
    #[serde(default)]
    skills: BTreeMap<String, BookEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct BookEntry {
    /// Where it is shared, by store key (`everyone` or the team Space's
    /// id), so a renamed Space keeps it.
    place: String,
    /// A digest of the owner's copy as it was shared ([`held_digest`]).
    person_digest: String,
    /// The team's version it became.
    revision: String,
}

fn book_path(settings_path: &Path) -> PathBuf {
    team_path(settings_path).with_file_name(SHARED_BOOK)
}

fn read_book(settings_path: &Path) -> SharedBook {
    match fs::read(book_path(settings_path)) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            log::warn!("[team skills] the record of shared skills is unreadable: {error}");
            SharedBook::default()
        }),
        Err(_) => SharedBook::default(),
    }
}

fn write_book(settings_path: &Path, book: &SharedBook) -> Result<(), WenlanError> {
    use std::io::Write;
    let path = book_path(settings_path);
    let dir = path
        .parent()
        .ok_or_else(|| validation("no folder for the record of shared skills"))?;
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(serde_json::to_string_pretty(book)?.as_bytes())?;
    tmp.flush()?;
    tmp.persist(&path)
        .map_err(|error| WenlanError::Io(error.error))?;
    Ok(())
}

// ── The store ──────────────────────────────────────────────────────────

/// The folder that holds the team's shared skills, one folder per place.
fn skills_root(file: &TeamFile, settings_path: &Path) -> Option<PathBuf> {
    let info = file.info().filter(|info| version::is_safe_id(&info.id))?;
    Some(team_library::team_dir(&team_path(settings_path), &info.id)?.join("skills"))
}

/// The store key of a place: `everyone`, or the team Space's id. `None`
/// for a name that is not a team Space here.
fn place_key(
    file: &TeamFile,
    settings_path: &Path,
    space: &str,
) -> Result<Option<String>, WenlanError> {
    if space == SPACE {
        return Ok(Some(SPACE.to_string()));
    }
    if name_looks_secret(space) {
        return Ok(None);
    }
    if let Some(folder) = team::hosted_folder(settings_path, space)? {
        return Ok(team::hosted_space_id(&folder).filter(|id| version::is_safe_id(id)));
    }
    Ok(team_library::groups_in(&team_path(settings_path), file)?
        .into_iter()
        .find(|group| group.name == space && version::is_safe_id(&group.id))
        .map(|group| group.id))
}

/// Each place's name by its store key.
fn place_names(
    file: &TeamFile,
    settings_path: &Path,
) -> Result<BTreeMap<String, String>, WenlanError> {
    let mut names = BTreeMap::from([(SPACE.to_string(), SPACE.to_string())]);
    for (name, folder) in team::hosted_spaces(settings_path)? {
        if let Some(id) = team::hosted_space_id(&folder) {
            names.insert(id, name);
        }
    }
    for group in team_library::groups_in(&team_path(settings_path), file)? {
        names.entry(group.id).or_insert(group.name);
    }
    names.retain(|_, name| !name_looks_secret(name));
    Ok(names)
}

/// The page id of skill `name` in the place with store key `key`.
fn skill_page_id(key: &str, name: &str) -> String {
    format!(
        "{SKILL_ID_PREFIX}{key}-{}",
        &version::sha256_hex(name.as_bytes())[..32]
    )
}

fn lock_place(folder: &Path) -> Result<File, WenlanError> {
    fs::create_dir_all(folder)?;
    let file = open_lock(&folder.join("skills.lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    Ok(file)
}

/// Every shared-skill version must be the owner's own, locked, and read
/// back exactly as it was written.
fn check_skill_version(read: &version::PageVersion, id: &str) -> Result<(), WenlanError> {
    if read.page.id.as_deref() != Some(id)
        || read.page.title != SKILL_TITLE
        || read.meta.author.kind != version::AuthorKind::Person
        || !read.meta.locked
        || version::file_kind(&read.meta) != version::PAGES_DIR
        || !crate::member_view::MemberSnapshot::approved_rules_match(read)
    {
        return Err(validation("invalid shared team skill version"));
    }
    Ok(())
}

/// The skill a live version holds, checked as a team server sends it.
fn skill_of(read: &version::PageVersion, key: &str) -> Result<TeamProjectSkill, WenlanError> {
    let skill: TeamProjectSkill = serde_json::from_str(&read.page.body)
        .map_err(|_| validation("a shared team skill is not readable"))?;
    if read.page.id.as_deref() != Some(skill_page_id(key, &skill.name).as_str()) {
        return Err(validation("a shared team skill is under another name"));
    }
    project_sync::validate_one(&skill).map_err(|error| validation(error.to_string()))?;
    Ok(skill)
}

/// The head of one shared-skill page (live or archived).
fn page_head(folder: &Path, id: &str) -> Result<(Option<version::PageVersion>, u32), WenlanError> {
    let history = version::read_page(folder, id);
    let Some(head) = history
        .pages
        .get(id)
        .and_then(|versions| version::head(versions))
    else {
        return Ok((None, history.skipped));
    };
    if head.leaves.len() != 1 {
        return Err(WenlanError::Conflict(
            "the team's copy of a shared skill has competing versions".into(),
        ));
    }
    check_skill_version(head.winner, id)?;
    Ok((Some(head.winner.clone()), history.skipped))
}

/// The live skills of one place, by name, with their versions. A page that
/// cannot be read safely is left out.
fn live_skills(
    folder: &Path,
    key: &str,
) -> BTreeMap<String, (version::PageVersion, TeamProjectSkill)> {
    let read = version::read_folder(folder);
    let mut live = BTreeMap::new();
    for (id, versions) in &read.pages {
        if !id.starts_with(SKILL_ID_PREFIX) {
            continue;
        }
        let Some(head) = version::head(versions) else {
            continue;
        };
        let checked = if head.leaves.len() != 1 {
            Err(validation("competing versions"))
        } else {
            check_skill_version(head.winner, id)
        };
        if let Err(error) = checked {
            log::warn!("[team skills] a shared skill is left out: {error}");
            continue;
        }
        if head.winner.meta.archived {
            continue;
        }
        match skill_of(head.winner, key) {
            Ok(skill) => {
                live.insert(skill.name.clone(), (head.winner.clone(), skill));
            }
            Err(error) => log::warn!("[team skills] a shared skill is left out: {error}"),
        }
    }
    live
}

/// The place (its store key) where `name` is shared now, if any.
fn shared_place(root: &Path, name: &str) -> Option<String> {
    version::sub_dirs(root)
        .into_iter()
        .find(|(key, folder)| live_skills(folder, key).contains_key(name))
        .map(|(key, _)| key)
}

/// Writes one version of a shared-skill page as the owner.
fn write_skill_version(
    folder: &Path,
    owner: &str,
    id: &str,
    parent: Option<String>,
    body: &str,
    archived: bool,
) -> Result<String, WenlanError> {
    let mut page = PageFile::new(SKILL_TITLE, body);
    page.id = Some(id.to_string());
    let mut meta = metadata(body, parent, owner, version::AuthorKind::Person, &now());
    meta.archived = archived;
    let (sha, _) = version::write_version(folder, owner, id, &version::render(&page, &meta))?;
    Ok(sha)
}

// ── The owner shares and stops sharing ─────────────────────────────────

/// Call only after authenticating the person on the team host's loopback
/// daemon. Shares the person's own skill `name` (`held`, as their skills
/// list holds it) with the team in `space` (`everyone` or a team Space),
/// or shares a new version of it there. One yes shares it: there is no
/// review step.
pub fn share_skill(
    settings_path: &Path,
    space: &str,
    name: &str,
    held: Option<&HeldSkill>,
) -> Result<SkillShared, SkillShareError> {
    share_skill_replacing(settings_path, space, name, held, false)
}

/// [`share_skill`]; a team's copy that holds a teammate's accepted change
/// is replaced only with `replace` (the person said yes to that), and is
/// refused as [`SkillRefusal::TeammateChange`] otherwise.
pub fn share_skill_replacing(
    settings_path: &Path,
    space: &str,
    name: &str,
    held: Option<&HeldSkill>,
    replace: bool,
) -> Result<SkillShared, SkillShareError> {
    // Only a follow (with a place) shares nothing.
    share_in(settings_path, space, name, held, None, replace)?
        .ok_or(SkillShareError::Review(ReviewError::NotConfigured))
}

/// [`share_skill`]; with `follow` (the store key and team version the
/// owner's record held), shares only while that record still says the
/// skill is shared there and the team's copy is still that version (an
/// accepted teammate's offer is not written over by the owner's edit),
/// checked under the team's lock, and is `Ok(None)` otherwise.
fn share_in(
    settings_path: &Path,
    space: &str,
    name: &str,
    held: Option<&HeldSkill>,
    follow: Option<(&str, &str)>,
    replace: bool,
) -> Result<Option<SkillShared>, SkillShareError> {
    let fail = |refusal| refused(refusal, name, space);
    let held = held.ok_or_else(|| fail(SkillRefusal::NotYours))?;
    // What a team may never receive is said first: no step on the person's
    // own tools would change it.
    let skill = project_sync::shareable(name, &held.files)
        .map_err(|reason| fail(SkillRefusal::NotShareable(reason.into())))?;
    match &held.scope {
        HeldSkillScope::Every => {}
        HeldSkillScope::Tools { tools } => {
            let tools = tools
                .iter()
                .map(|id| {
                    crate::rulesync_personal::PERSONAL_TARGETS
                        .iter()
                        // A setup target's id, or a saved skill's tool.
                        .find(|target| {
                            target.id == id
                                || serde_json::to_value(target.tool)
                                    .is_ok_and(|tool| tool.as_str() == Some(id.as_str()))
                        })
                        .map_or("one AI tool", |target| target.tool.display_name())
                        .to_string()
                })
                .collect();
            return Err(fail(SkillRefusal::OneTool {
                tools,
                step: held.to_all_tools.clone(),
            }));
        }
        HeldSkillScope::Space { .. } => return Err(fail(SkillRefusal::OneSpace)),
    }
    let body = serde_json::to_string(&skill).map_err(WenlanError::from)?;
    // Members read a place through its Rules page: a place with none yet
    // gets its empty first version, which renders nothing.
    ensure_library_masters(settings_path, space)?;

    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let owner = host_owner(&file)?;
    let root = skills_root(&file, settings_path).ok_or(ReviewError::NotConfigured)?;
    let key =
        place_key(&file, settings_path, space)?.ok_or_else(|| fail(SkillRefusal::NotTeamSpace))?;
    if let Some((place, _)) = follow {
        // Stopped, or moved, while the edit was read: nothing follows.
        let recorded = read_book(settings_path)
            .skills
            .get(name)
            .map(|entry| entry.place.clone());
        if recorded.as_deref() != Some(place) || key != place {
            return Ok(None);
        }
    }
    let folder = root.join(&key);
    let _lock = lock_place(&folder)?;
    if let Some(other) = shared_place(&root, name).filter(|other| other != &key) {
        let names = place_names(&file, settings_path)?;
        let place = names.get(&other).cloned().unwrap_or_default();
        return Err(fail(SkillRefusal::SharedElsewhere(place)));
    }
    let id = skill_page_id(&key, name);
    let (head, skipped) = page_head(&folder, &id)?;
    if skipped > 0 {
        return Err(fail(SkillRefusal::Unreadable));
    }
    let live = head.as_ref().filter(|head| !head.meta.archived);
    if let Some((_, revision)) = follow {
        if live.map(|head| head.sha.as_str()) != Some(revision) {
            return Ok(None);
        }
    }
    let (revision, outcome) = match live {
        Some(head) if head.page.body == body => (head.sha.clone(), "unchanged"),
        _ => {
            if let Some(head) = live.filter(|_| !replace) {
                let shared = read_book(settings_path)
                    .skills
                    .get(name)
                    .filter(|entry| entry.place == key)
                    .map(|entry| entry.revision.clone());
                if teammate_change(&file, &folder, &id, head, shared.as_deref()).is_some() {
                    return Err(fail(SkillRefusal::TeammateChange));
                }
            }
            let others = live_skills(&folder, &key);
            let (count, bytes) = others
                .iter()
                .filter(|(other, _)| other.as_str() != name)
                .fold((1, body.len()), |(count, bytes), (_, (read, _))| {
                    (count + 1, bytes + read.page.body.len())
                });
            if count > project_sync::MAX_SHARED_SKILLS || bytes > project_sync::MAX_SHARED_BYTES {
                return Err(fail(SkillRefusal::PlaceFull));
            }
            let sha = write_skill_version(
                &folder,
                &owner.id,
                &id,
                head.as_ref().map(|head| head.sha.clone()),
                &body,
                false,
            )?;
            (sha, if live.is_some() { "updated" } else { "shared" })
        }
    };
    let mut book = read_book(settings_path);
    book.skills.insert(
        name.to_string(),
        BookEntry {
            place: key,
            person_digest: held.digest(),
            revision,
        },
    );
    write_book(settings_path, &book)?;
    Ok(Some(SkillShared {
        name: name.to_string(),
        space: space.to_string(),
        outcome,
    }))
}

/// The refusal for a skill the person holds that is kept out of their
/// skills list because a file looks like a password or key. The text is
/// never repeated.
pub fn key_like_refusal(name: &str, space: &str) -> SkillShareError {
    refused(
        SkillRefusal::NotShareable(NotShareableReason::LooksLikeKey),
        name,
        space,
    )
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Stops sharing skill `name` with the team, wherever it is
/// shared: members read it as gone. The owner's own copy is not touched.
pub fn unshare_skill(settings_path: &Path, name: &str) -> Result<SkillShared, SkillShareError> {
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let owner = host_owner(&file)?;
    let root = skills_root(&file, settings_path).ok_or(ReviewError::NotConfigured)?;
    let key =
        shared_place(&root, name).ok_or_else(|| refused(SkillRefusal::NotShared, name, ""))?;
    let space = place_names(&file, settings_path)?
        .get(&key)
        .cloned()
        .unwrap_or_default();
    let folder = root.join(&key);
    let _lock = lock_place(&folder)?;
    let id = skill_page_id(&key, name);
    let (head, skipped) = page_head(&folder, &id)?;
    if skipped > 0 {
        return Err(refused(SkillRefusal::Unreadable, name, &space));
    }
    let head = head
        .filter(|head| !head.meta.archived)
        .ok_or_else(|| refused(SkillRefusal::NotShared, name, &space))?;
    write_skill_version(
        &folder,
        &owner.id,
        &id,
        Some(head.sha.clone()),
        &head.page.body,
        true,
    )?;
    let mut book = read_book(settings_path);
    if book.skills.remove(name).is_some() {
        write_book(settings_path, &book)?;
    }
    Ok(SkillShared {
        name: name.to_string(),
        space,
        outcome: "stopped",
    })
}

/// After the person changed their own skill `name` through Wenlan: when it
/// is shared, the team's copy follows (`held` is the new copy, `None` when
/// the person no longer holds it, which changes nothing). `Ok(None)` when
/// it is not shared.
pub fn follow_person_edit(
    settings_path: &Path,
    name: &str,
    held: Option<&HeldSkill>,
) -> Result<Option<SkillShared>, SkillShareError> {
    let Some(entry) = read_book(settings_path).skills.remove(name) else {
        return Ok(None);
    };
    let Some(held) = held else {
        return Ok(None);
    };
    if held.digest() == entry.person_digest {
        return Ok(None);
    }
    // The place's name now: a renamed Space keeps the share.
    let space = {
        let path = team_path(settings_path);
        let _authority = authority_lock(&path)?;
        let file = team::read_team(&path)?;
        place_names(&file, settings_path)?.remove(&entry.place)
    };
    let Some(space) = space else {
        return Ok(None);
    };
    share_in(
        settings_path,
        &space,
        name,
        Some(held),
        Some((&entry.place, &entry.revision)),
        false,
    )
}

/// Whether this computer's record says the owner shares skill `name`.
pub fn is_shared_here(settings_path: &Path, name: &str) -> bool {
    read_book(settings_path).skills.contains_key(name)
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. The team's name and each skill its owner shares, by name.
pub fn host_shared_skills(
    settings_path: &Path,
) -> Result<(String, Vec<HostSharedSkill>), ReviewError> {
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    host_owner(&file)?;
    let info = file.info().ok_or(ReviewError::NotConfigured)?;
    let Some(root) = skills_root(&file, settings_path) else {
        return Ok((info.name.unwrap_or_default(), Vec::new()));
    };
    let names = place_names(&file, settings_path)?;
    let book = read_book(settings_path);
    let mut shared = Vec::new();
    for (key, folder) in version::sub_dirs(&root) {
        let Some(space) = names.get(&key) else {
            continue;
        };
        for (name, (read, _)) in live_skills(&folder, &key) {
            let entry = book.skills.get(&name).filter(|entry| entry.place == key);
            let teammate_change = teammate_change(
                &file,
                &folder,
                &skill_page_id(&key, &name),
                &read,
                entry.map(|entry| entry.revision.as_str()),
            );
            shared.push(HostSharedSkill {
                name,
                space: space.clone(),
                revision: read.sha,
                approved_at: Some(read.meta.ts).filter(|ts| !ts.is_empty()),
                person_digest: entry.map(|entry| entry.person_digest.clone()),
                teammate_change,
            });
        }
    }
    shared.sort_by(|a, b| (&a.name, &a.space).cmp(&(&b.name, &b.space)));
    Ok((info.name.unwrap_or_default(), shared))
}

/// The skills shared in the place with store key `key` (`everyone` or a
/// team Space's id), as a member receives them, by name.
pub(crate) fn member_skills(
    file: &TeamFile,
    settings_path: &Path,
    key: &str,
) -> Vec<TeamSharedSkill> {
    let Some(root) = skills_root(file, settings_path) else {
        return Vec::new();
    };
    if !version::is_safe_id(key) {
        return Vec::new();
    }
    live_skills(&root.join(key), key)
        .into_values()
        .map(|(read, skill)| TeamSharedSkill {
            name: skill.name,
            revision: read.sha,
            approved_at: Some(read.meta.ts).filter(|ts| !ts.is_empty()),
            files: skill.files,
        })
        .collect()
}

/// Checks one shared skill a teammate's computer received, as the team
/// server checks it before sending.
#[cfg(test)]
pub(crate) fn check_received(skill: &TeamSharedSkill) -> Result<(), WenlanError> {
    received_size(skill).map(|_| ())
}

/// [`check_received`], with the skill's size as the limit on one place's
/// skills together counts it ([`project_sync::MAX_SHARED_BYTES`]).
pub(crate) fn received_size(skill: &TeamSharedSkill) -> Result<usize, WenlanError> {
    project_sync::validate_one(&TeamProjectSkill {
        name: skill.name.clone(),
        files: skill.files.clone(),
    })
    .map_err(|error| validation(error.to_string()))
}

/// Whether a received skill's name, a file's path or a line of its text
/// looks like a password or key.
pub(crate) fn received_looks_like_key(skill: &TeamSharedSkill) -> bool {
    crate::rulesync_personal::reject_secret_lines(&skill.name).is_err()
        || skill.files.iter().any(|file| {
            crate::rulesync_personal::reject_secret_lines(&file.path).is_err()
                || crate::rulesync_personal::reject_secret_lines(&file.text).is_err()
        })
}

/// The most skills one team place shares, and bytes of them together
/// (the project-skill limits, [`project_sync::MAX_SHARED_SKILLS`]).
pub(crate) const PLACE_LIMITS: (usize, usize) = (
    project_sync::MAX_SHARED_SKILLS,
    project_sync::MAX_SHARED_BYTES,
);

#[path = "rulesync_team_skill_offers.rs"]
pub mod offers;

#[cfg(test)]
#[path = "rulesync_team_skills_test.rs"]
mod tests;
