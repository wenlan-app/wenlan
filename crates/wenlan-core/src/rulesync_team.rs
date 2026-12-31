// SPDX-License-Identifier: Apache-2.0

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs::{self, File};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use wenlan_types::team::{
    TeamAccess, TeamFileList, TeamInfo, TeamMemberRules, TeamMemberRulesScope,
    TeamMemberSkillScope, TeamProjectSkill, TeamRole, TeamRuleGroupChange, TeamRulesHostDecision,
    TeamRulesHostProposal, TeamRulesManifest, TeamRulesOffer, TeamRulesOfferCode,
    TeamRulesOfferReceipt, TeamRulesOfferRefusal, TeamRulesOfferState, TeamRulesOwnOffer,
    TeamRulesProject, TeamRulesProposal,
};

use crate::error::WenlanError;
use crate::repo_wiki;
use crate::rulesync_personal::reject_secret_lines;
use crate::shared_space::{self, remote, version};
use crate::skill_registry::{self, project_sync};
use crate::store::format::page::PageFile;
use crate::team::{self, CredentialKind, Member, TeamFile};
use crate::team_library;

pub const SPACE: &str = "everyone";
const TITLE: &str = "Rules";
pub(crate) const ID_PREFIX: &str = "team-rules-";
const ACCEPTS: &str = "accepts_team_proposal";

#[path = "rulesync_team_skills.rs"]
pub mod skills;

#[path = "rulesync_team_replace.rs"]
pub mod replace;

#[path = "rulesync_team_locks.rs"]
pub mod locks;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TeamRuleLayer {
    pub id: String,
    pub name: String,
    pub markdown: String,
    pub revision: String,
    pub synced_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<TeamRulesProject>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skills: Vec<TeamProjectSkill>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub proposal_decisions: BTreeMap<String, bool>,
    /// When this version was approved (the version's own timestamp).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_at: Option<String>,
    /// The rule groups on this page the team locked, as received with it
    /// (UX-RULE-SHARE-9). A layer this computer hosts carries none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locked: Vec<wenlan_types::team::TeamRuleLock>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReviewError {
    #[error("the active team grant or person session does not allow this Rules action")]
    Forbidden,
    #[error("this Space has no hosted Rules master")]
    NotConfigured,
    /// The change would take a locked rule group (by its heading) off the
    /// page, or repeat its heading so no one group is locked: it is
    /// unlocked first.
    #[error("This change takes out the locked rule \"{0}\". Unlock it first, then accept.")]
    LockedRuleRemoved(String),
    #[error(transparent)]
    Failed(#[from] WenlanError),
}

pub fn load_layers(settings_path: &Path) -> Result<Vec<TeamRuleLayer>, WenlanError> {
    load_scope_layers(settings_path, false)
}

pub fn load_project_layers(settings_path: &Path) -> Result<Vec<TeamRuleLayer>, WenlanError> {
    load_scope_layers(settings_path, true)
}

pub fn hosted_project_layer(
    settings_path: &Path,
    space: &str,
) -> Result<Option<TeamRuleLayer>, WenlanError> {
    let Some(hosted) = hosted_rules(&team_path(settings_path), settings_path, space)? else {
        return Ok(None);
    };
    if hosted.project.is_none() {
        return Ok(None);
    }
    let Some(rules) = hosted.head()? else {
        return Ok(None);
    };
    if rules.meta.parent.is_none() && rules.page.body.is_empty() {
        // The seed lets a Write holder review the first proposal without
        // clearing existing repo rules before that proposal is approved.
        return Ok(None);
    }
    hosted.layer(settings_path, &rules).map(Some)
}

/// The exact approved master for a hosted Space. Do not consult local
/// Rules-folder pages, a member's cached layer, or pending proposals.
pub fn approved_hosted_rules(
    settings_path: &Path,
    space: &str,
) -> Result<Option<(String, String)>, WenlanError> {
    let Some(hosted) = hosted_rules(&team_path(settings_path), settings_path, space)? else {
        return Ok(None);
    };
    Ok(hosted
        .head()?
        .map(|rules| (hosted.info.id, rules.page.body)))
}

/// Reads the project master for this exact local Space, using its current team grant.
pub fn project_layer_for_local_space(
    settings_path: &Path,
    local_space: &str,
) -> Result<Option<TeamRuleLayer>, WenlanError> {
    if let Some(layer) =
        shared_space::cached_project_rule_layer_for_space(settings_path, local_space)?
    {
        check_markdown(&layer.markdown)?;
        check_skills(layer.project.is_some(), &layer.skills)?;
        return Ok(Some(layer));
    }
    hosted_project_layer(settings_path, local_space)
}

fn load_scope_layers(
    settings_path: &Path,
    projects: bool,
) -> Result<Vec<TeamRuleLayer>, WenlanError> {
    let mut layers = std::collections::BTreeMap::<String, TeamRuleLayer>::new();
    // The pages received from each team's server (one project's rules
    // only: the team-wide page goes into the person's own tool files), and
    // those pulled through a Space linked to it; the newest of the same
    // page wins.
    let received = if projects {
        shared_space::received_project_layers(settings_path)?
    } else {
        Vec::new()
    };
    for layer in shared_space::cached_team_rule_layers(settings_path)?
        .into_iter()
        .chain(received)
        .filter(|layer| layer.project.is_some() == projects)
    {
        check_markdown(&layer.markdown)?;
        check_markdown(&layer.name)?;
        check_skills(layer.project.is_some(), &layer.skills)?;
        if layers
            .get(&layer.id)
            .is_none_or(|cached| cached.synced_at < layer.synced_at)
        {
            layers.insert(layer.id.clone(), layer);
        }
    }
    let file = team::read_team(&team_path(settings_path))?;
    let spaces = if projects {
        readable_scope_names(&file, settings_path)?
            .into_iter()
            .filter(|space| space != SPACE)
            .collect()
    } else {
        vec![SPACE.to_string()]
    };
    for space in spaces {
        if let Some(hosted) = scope_rules_in(&file, settings_path, &space)? {
            let history = hosted.history();
            let Some(rules) = approved_head(&history, &hosted.page_id)? else {
                continue;
            };
            if is_empty_seed(&hosted, rules) {
                // A library Space's empty seed must not clear a checkout's
                // existing rules before its first change is accepted.
                continue;
            }
            let mut local = hosted.layer(settings_path, rules)?;
            if let Some(owner) = file
                .members
                .iter()
                .find(|member| member.role == TeamRole::Owner && member.is_active())
            {
                local.proposal_decisions = decisions_for(&history, &hosted.page_id, &owner.id);
            }
            layers.insert(local.id.clone(), local);
        }
    }
    let mut layers: Vec<_> = layers.into_values().collect();
    layers.sort_by(|a, b| (&a.name, &a.id).cmp(&(&b.name, &b.id)));
    Ok(layers)
}

pub(crate) fn team_path(settings_path: &Path) -> PathBuf {
    settings_path.with_file_name(team::TEAM_FILE)
}

pub(crate) fn hosted_owner(settings_path: &Path) -> Result<Option<String>, WenlanError> {
    let file = team::read_team(&team_path(settings_path))?;
    Ok(file
        .members
        .into_iter()
        .find(|member| member.role == TeamRole::Owner && member.is_active())
        .map(|member| member.id))
}

/// A layer's id: the team's own for the team-wide page, else one made from
/// the team and the Space.
pub(crate) fn layer_id(team_id: &str, project: Option<&TeamRulesProject>) -> String {
    if project.is_some() {
        page_id(team_id, project)
    } else {
        team_id.to_string()
    }
}

fn page_id(team_id: &str, project: Option<&TeamRulesProject>) -> String {
    let scope = project.map_or_else(
        || team_id.to_string(),
        |project| format!("{team_id}\n{}", project.space_id),
    );
    format!("{ID_PREFIX}{}", version::sha256_hex(scope.as_bytes()))
}

/// Whether a project Rules layer was published by the server represented by a team layer.
/// Project IDs are derived from the server ID and bound Space ID, so this keeps the server
/// association without exposing a server URL or credential in the layer.
pub fn project_layer_belongs_to_team(
    team_layer: &TeamRuleLayer,
    project_layer: &TeamRuleLayer,
) -> bool {
    project_layer
        .project
        .as_ref()
        .is_some_and(|project| project_layer.id == page_id(&team_layer.id, Some(project)))
}

/// The stable origin identifier can cross the team boundary without a URL or credentials.
pub fn repo_identity(remote: &str) -> Option<String> {
    if let Some(slug) = repo_wiki::github_slug(remote) {
        return Some(version::sha256_hex(
            format!("github.com/{}", slug.to_ascii_lowercase()).as_bytes(),
        ));
    }
    let id = if Path::new(remote).is_absolute() {
        remote.to_string()
    } else if let Ok(url) = reqwest::Url::parse(remote) {
        if url.scheme() == "file" {
            url.to_file_path().ok()?.to_string_lossy().into_owned()
        } else {
            let host = url.host_str()?;
            let authority = url
                .port()
                .map_or_else(|| host.to_string(), |port| format!("{host}:{port}"));
            let path = url.path().trim_end_matches('/').trim_end_matches(".git");
            if host == "github.com" {
                format!("{authority}{}", path.to_ascii_lowercase())
            } else {
                format!("{authority}{path}")
            }
        }
    } else {
        let (host, path) = remote.split_once(':')?;
        let host = host.rsplit('@').next()?;
        if host.is_empty() || path.is_empty() {
            return None;
        }
        format!(
            "{}/{}",
            host.to_ascii_lowercase(),
            path.trim_start_matches('/')
                .trim_end_matches('/')
                .trim_end_matches(".git")
        )
    };
    Some(version::sha256_hex(id.as_bytes()))
}

pub fn is_master_page(id: &str) -> bool {
    id.strip_prefix(ID_PREFIX).is_some_and(is_sha)
}

fn is_sha(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn validation(message: impl Into<String>) -> WenlanError {
    WenlanError::Validation(message.into())
}

pub(crate) fn check_markdown(markdown: &str) -> Result<(), WenlanError> {
    reject_secret_lines(markdown).map_err(|error| validation(error.to_string()))
}

/// Whether a Space name looks like a password or key, by the same check as
/// Rules text. Such a name is never made a team-library Space, and one made
/// before is skipped, so its name never lands in a tool file.
pub fn name_looks_secret(name: &str) -> bool {
    reject_secret_lines(name).is_err()
}

fn new_page(id: &str, markdown: &str) -> PageFile {
    let mut page = PageFile::new(TITLE, markdown);
    page.id = Some(id.to_string());
    page
}

fn metadata(
    markdown: &str,
    base: Option<String>,
    member: &str,
    kind: version::AuthorKind,
    ts: &str,
) -> version::VersionMeta {
    version::VersionMeta {
        parent: base,
        merged: Vec::new(),
        body_digest: version::body_digest(markdown),
        author: version::Author {
            member: member.to_string(),
            kind,
            agent: None,
        },
        ts: ts.to_string(),
        archived: false,
        imported: false,
        locked: true,
        proposal: false,
        decides: None,
        device: None,
        stay: None,
    }
}

/// The one line under a rules heading in a file Wenlan writes: the layer
/// and the day its version was approved, for example
/// `Project rules · approved 2026-11-27`. It names no Space, team or person,
/// since the file may be committed to a public repository; those names stay
/// in Wenlan. `None` when the day is not known.
pub fn rules_source_line(layer: &str, approved_at: Option<&str>) -> Option<String> {
    let at = approved_at?.trim();
    let date = at.get(..10)?;
    let plain = date.bytes().enumerate().all(|(index, byte)| match index {
        4 | 7 => byte == b'-',
        _ => byte.is_ascii_digit(),
    });
    plain.then(|| format!("{layer} rules · approved {date}"))
}

impl TeamRuleLayer {
    /// [`rules_source_line`] for this layer's approved version.
    pub fn source_line(&self, layer: &str) -> Option<String> {
        rules_source_line(layer, self.approved_at.as_deref())
    }
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339()
}

struct HostedRules {
    info: TeamInfo,
    page_id: String,
    folder: PathBuf,
    project: Option<TeamRulesProject>,
    /// Kept in the team library on the host, not in a hosted Space folder.
    library: bool,
    /// The team's locks file ([`locks::LOCKS_FILE`]).
    locks: PathBuf,
}

fn hosted_rules(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
) -> Result<Option<HostedRules>, WenlanError> {
    hosted_rules_in(&team::read_team(team_path)?, settings_path, space)
}

fn hosted_rules_in(
    file: &TeamFile,
    settings_path: &Path,
    space: &str,
) -> Result<Option<HostedRules>, WenlanError> {
    let Some(info) = file.info() else {
        return Ok(None);
    };
    let Some(folder) = team::hosted_folder(settings_path, space)? else {
        return Ok(None);
    };
    let project = if space == SPACE {
        if !file.everyone.contains_key(space) {
            return Ok(None);
        }
        None
    } else {
        let Some(binding) =
            repo_wiki::binding_at(&settings_path.with_file_name("repo-wiki.json"), space)?
        else {
            return Ok(None);
        };
        let Some(space_id) = team::hosted_space_id(&folder) else {
            return Ok(None);
        };
        let repo_id = binding.remote_url.as_deref().and_then(repo_identity);
        check_markdown(space)?;
        Some(TeamRulesProject {
            space: space.to_string(),
            space_id,
            repo_id,
        })
    };
    if !version::is_safe_id(&info.id) {
        return Ok(None);
    }
    Ok(Some(HostedRules {
        page_id: page_id(&info.id, project.as_ref()),
        info,
        folder,
        project,
        library: false,
        locks: locks::locks_path(settings_path),
    }))
}

/// The Rules master the team host itself reads and changes for `space`.
/// A name with a hosted Space folder keeps that folder's master, even while
/// it is not usable yet (no repository bound, no team-wide grant): the
/// library fallback never takes over a hosted name, so binding it later
/// cannot move its Rules. Only a name without a hosted folder is looked up
/// in the team library: `everyone` is the team-wide page, any other name is
/// the library Space of exactly that name.
fn scope_rules_in(
    file: &TeamFile,
    settings_path: &Path,
    space: &str,
) -> Result<Option<HostedRules>, WenlanError> {
    if team::hosted_folder(settings_path, space)?.is_some() {
        return hosted_rules_in(file, settings_path, space);
    }
    let Some(info) = file.info().filter(|info| version::is_safe_id(&info.id)) else {
        return Ok(None);
    };
    let team_path = team_path(settings_path);
    let Some(rules) = team_library::team_dir(&team_path, &info.id).map(|dir| dir.join("rules"))
    else {
        return Ok(None);
    };
    let (folder, project) = if space == SPACE {
        let folder = rules.join(SPACE);
        if !folder.is_dir() {
            return Ok(None);
        }
        (folder, None)
    } else {
        let Some(group) = team_library::groups_in(&team_path, file)?
            .into_iter()
            .find(|group| group.name == space && version::is_safe_id(&group.id))
        else {
            return Ok(None);
        };
        if name_looks_secret(space) {
            return Err(validation(format!(
                "The team Space {} has a name that looks like a password or key, so its Rules are not used. Rename that Space.",
                group.id
            )));
        }
        // The repository comes from a binding of the same-named local Space.
        let repo_id =
            repo_wiki::binding_at(&settings_path.with_file_name("repo-wiki.json"), space)?
                .and_then(|binding| binding.remote_url.as_deref().and_then(repo_identity));
        (
            rules.join(&group.id),
            Some(TeamRulesProject {
                space: space.to_string(),
                space_id: group.id,
                repo_id,
            }),
        )
    };
    Ok(Some(HostedRules {
        page_id: page_id(&info.id, project.as_ref()),
        info,
        folder,
        project,
        library: true,
        locks: locks::locks_path(settings_path),
    }))
}

/// Every name the team host may keep Rules for: the team-wide page, its
/// hosted Spaces and its library Spaces.
/// Refuses when the team library cannot be read: the host's own review
/// must not silently miss a library Space.
fn host_scope_names(file: &TeamFile, settings_path: &Path) -> Result<Vec<String>, WenlanError> {
    scope_names(
        settings_path,
        team_library::groups_in(&team_path(settings_path), file)?,
    )
}

/// The same names for rendering and for routing a tool-file proposal: an
/// unreadable team library counts as having no Spaces, so hosted Spaces and
/// joined teams' cached layers keep working.
fn readable_scope_names(file: &TeamFile, settings_path: &Path) -> Result<Vec<String>, WenlanError> {
    let groups = team_library::groups_in(&team_path(settings_path), file).unwrap_or_else(|error| {
        log::warn!(
            "[rulesync-team] team library unreadable; its Spaces' Rules are skipped: {error}"
        );
        Vec::new()
    });
    scope_names(settings_path, groups)
}

fn scope_names(
    settings_path: &Path,
    groups: Vec<wenlan_types::team_library::TeamGroup>,
) -> Result<Vec<String>, WenlanError> {
    let mut names = BTreeSet::from([SPACE.to_string()]);
    let hosted = team::hosted_spaces(settings_path)?
        .into_iter()
        .map(|(space, folder)| (space, team::hosted_space_id(&folder).unwrap_or_default()));
    let library = groups.into_iter().map(|group| (group.name, group.id));
    names.extend(hosted.chain(library).filter_map(|(name, id)| {
        if name_looks_secret(&name) {
            skipped_secret_name(&id);
            return None;
        }
        Some(name)
    }));
    Ok(names.into_iter().collect())
}

/// Logs a team Space left out because its name looks like a secret, by its
/// id: the name is what looks like the secret.
fn skipped_secret_name(id: &str) {
    log::warn!("[rulesync-team] team Space {id} skipped: its name looks like a password or key");
}

/// A library page's first, still-empty version, which renders nothing.
fn is_empty_seed(hosted: &HostedRules, rules: &version::PageVersion) -> bool {
    hosted.library && rules.meta.parent.is_none() && rules.page.body.is_empty()
}

/// Whether `hosted`'s approved Rules reach a bound checkout: a Space bound to
/// a repository whose approved page is more than an empty seed.
fn renders_in_a_checkout(hosted: &HostedRules) -> Result<bool, WenlanError> {
    if hosted
        .project
        .as_ref()
        .is_none_or(|project| project.repo_id.is_none())
    {
        return Ok(false);
    }
    let history = hosted.history();
    Ok(
        approved_head(&history, &hosted.page_id)?
            .is_some_and(|rules| !is_empty_seed(hosted, rules)),
    )
}

impl HostedRules {
    fn history(&self) -> version::FolderRead {
        version::read_page(&self.folder, &self.page_id)
    }

    fn head(&self) -> Result<Option<version::PageVersion>, WenlanError> {
        Ok(approved_head(&self.history(), &self.page_id)?.cloned())
    }

    fn file_path(&self, rules: &version::PageVersion) -> String {
        format!(
            "{}/{}/{}/{}/{}",
            version::MEMBERS_DIR,
            rules.meta.author.member,
            version::PAGES_DIR,
            self.page_id,
            version::version_file_name(&rules.sha)
        )
    }

    fn skills(&self, settings_path: &Path) -> Result<Vec<TeamProjectSkill>, WenlanError> {
        let Some(project) = self.project.as_ref().filter(|_| !self.library) else {
            return Ok(Vec::new());
        };
        let registry = if settings_path == shared_space::settings_path() {
            skill_registry::default_wenlan_root()
        } else {
            settings_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .to_path_buf()
        };
        project_sync::project_sources(&registry, &project.space).map_err(|_| {
            WenlanError::Generic("the project skill registry could not be read".into())
        })
    }

    fn layer(
        &self,
        settings_path: &Path,
        rules: &version::PageVersion,
    ) -> Result<TeamRuleLayer, WenlanError> {
        layer(
            &self.info,
            self.project.clone(),
            rules,
            rules.meta.ts.clone(),
            self.skills(settings_path)?,
        )
    }

    fn lock(&self) -> Result<File, WenlanError> {
        fs::create_dir_all(&self.folder)?;
        let file = open_lock(&self.folder.join("rules.lock"))?;
        fs2::FileExt::lock_exclusive(&file)?;
        Ok(file)
    }
}

fn open_lock(path: &Path) -> Result<File, WenlanError> {
    Ok(fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(path)?)
}

pub(crate) fn authority_lock(team_path: &Path) -> Result<File, WenlanError> {
    let file = open_lock(&team_path.with_extension("lock"))?;
    fs2::FileExt::lock_shared(&file)?;
    Ok(file)
}

fn approved_head<'a>(
    history: &'a version::FolderRead,
    id: &str,
) -> Result<Option<&'a version::PageVersion>, WenlanError> {
    let Some(head) = history
        .pages
        .get(id)
        .and_then(|versions| version::head(versions))
    else {
        return Ok(None);
    };
    if head.leaves.len() != 1 {
        return Err(WenlanError::Conflict(
            "the hosted Rules page has competing versions".into(),
        ));
    }
    check_approved(head.winner, id)?;
    Ok(Some(head.winner))
}

fn check_approved(rules: &version::PageVersion, id: &str) -> Result<(), WenlanError> {
    if rules.page.id.as_deref() != Some(id)
        || rules.page.title != TITLE
        || rules.meta.author.kind != version::AuthorKind::Person
        || !rules.meta.locked
        || rules.meta.archived
        || version::file_kind(&rules.meta) != version::PAGES_DIR
        || !crate::member_view::MemberSnapshot::approved_rules_match(rules)
    {
        return Err(validation("invalid approved team Rules version"));
    }
    check_markdown(&rules.page.body)
}

/// Creates the empty locked master when an eligible hosted Space first syncs.
pub(crate) fn ensure_hosted_master(settings_path: &Path, space: &str) -> Result<(), WenlanError> {
    let team_path = team_path(settings_path);
    if !team_path.is_file() {
        return Ok(());
    }
    let _authority = authority_lock(&team_path)?;
    let file = team::read_team(&team_path)?;
    let Some(hosted) = scope_rules_in(&file, settings_path, space)? else {
        return Ok(());
    };
    let Some(owner) = file
        .members
        .iter()
        .find(|member| member.role == TeamRole::Owner && member.is_active())
    else {
        return Ok(());
    };
    let _lock = hosted.lock()?;
    let history = hosted.history();
    // A version not read yet (a cloud placeholder) may be the page's first:
    // a seed beside it would make two competing first versions.
    if history.skipped == 0 && approved_head(&history, &hosted.page_id)?.is_none() {
        let page = new_page(&hosted.page_id, "");
        let meta = metadata("", None, &owner.id, version::AuthorKind::Person, &now());
        version::write_version(
            &hosted.folder,
            &owner.id,
            &hosted.page_id,
            &version::render(&page, &meta),
        )?;
    }
    Ok(())
}

/// Names the approved version in the existing authenticated shared Space file list.
pub fn hosted_manifest(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
) -> Result<Option<TeamRulesManifest>, WenlanError> {
    hosted_manifest_for(team_path, settings_path, space, None)
}

fn hosted_manifest_for(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
    member: Option<&str>,
) -> Result<Option<TeamRulesManifest>, WenlanError> {
    let Some(hosted) = hosted_rules(team_path, settings_path, space)? else {
        return Ok(None);
    };
    let history = hosted.history();
    let Some(rules) = approved_head(&history, &hosted.page_id)? else {
        return Ok(None);
    };
    Ok(Some(TeamRulesManifest {
        skills: hosted.skills(settings_path)?,
        file: hosted.file_path(rules),
        proposal_decisions: member
            .map(|member| decisions_for(&history, &hosted.page_id, member))
            .unwrap_or_default(),
        team: hosted.info,
        page_id: hosted.page_id,
        project: hosted.project,
    }))
}

/// Lists the shared page versions and the approved Rules version for a Space pull.
pub fn hosted_file_list(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
    folder: &Path,
    access: TeamAccess,
    pages: &team::SharedFolderPages,
    member: &str,
) -> Result<TeamFileList, WenlanError> {
    let rules = hosted_manifest_for(team_path, settings_path, space, Some(member))?;
    let mut files = team::list_folder_files(folder, pages);
    // Space pulls require the manifest's approved path in the file list.
    if let Some(rules) = rules.as_ref().filter(|rules| !files.contains(&rules.file)) {
        files.push(rules.file.clone());
    }
    // Suppress a deletion ID only when its exact event-bound archive is in the
    // scoped file list. `list_folder_files` has already verified its bytes,
    // lineage, stay and authorization receipt.
    let archived: HashSet<&str> = pages
        .deletions
        .iter()
        .filter_map(|(id, deletion)| {
            let archive = deletion.archive_hash.as_deref()?;
            files
                .iter()
                .any(|file| {
                    let mut parts = file.split('/');
                    parts.next() == Some(crate::shared_space::version::MEMBERS_DIR)
                        && parts.next().is_some()
                        && parts.next() == Some(crate::shared_space::version::PAGES_DIR)
                        && parts.next() == Some(id.as_str())
                        && parts
                            .next()
                            .and_then(crate::shared_space::version::version_sha)
                            == Some(archive)
                        && parts.next().is_none()
                })
                .then_some(id.as_str())
        })
        .collect();
    let mut deleted_pages: Vec<_> = pages
        .deleted
        .iter()
        .filter(|id| !archived.contains(id.as_str()))
        .cloned()
        .collect();
    deleted_pages.sort();
    Ok(TeamFileList {
        access,
        files,
        deleted_pages,
        refused_changes: Vec::new(),
        rules,
    })
}

/// Reads the Space's approved Rules version named by its file manifest.
pub fn read_hosted_rule_file(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
    path: &str,
) -> Result<Option<Vec<u8>>, WenlanError> {
    let Some(hosted) = hosted_rules(team_path, settings_path, space)? else {
        return Ok(None);
    };
    let Some(rules) = hosted
        .head()?
        .filter(|rules| hosted.file_path(rules) == path)
    else {
        return Ok(None);
    };
    let bytes = fs::read(hosted.folder.join(path))?;
    // The content must still match the version validated by `head`.
    Ok((version::sha256_hex(&bytes) == rules.sha).then_some(bytes))
}

fn layer(
    info: &TeamInfo,
    project: Option<TeamRulesProject>,
    rules: &version::PageVersion,
    synced_at: String,
    skills: Vec<TeamProjectSkill>,
) -> Result<TeamRuleLayer, WenlanError> {
    let name = info.name.as_deref().unwrap_or("Team");
    check_markdown(name)?;
    Ok(TeamRuleLayer {
        id: layer_id(&info.id, project.as_ref()),
        name: name.to_string(),
        markdown: rules.page.body.clone(),
        revision: rules.sha.clone(),
        synced_at,
        project,
        skills,
        proposal_decisions: BTreeMap::new(),
        approved_at: Some(rules.meta.ts.clone()),
        locked: Vec::new(),
    })
}

fn check_skills(project: bool, skills: &[TeamProjectSkill]) -> Result<(), WenlanError> {
    if !project && !skills.is_empty() {
        return Err(validation("project skills need a project Rules scope"));
    }
    project_sync::validate(skills).map_err(|error| validation(error.to_string()))
}

/// Reads only the approved version named by the authenticated pull response.
pub(crate) fn pulled_layer(
    link: &shared_space::HostLink,
    list: &TeamFileList,
    bytes: &[u8],
) -> Result<Option<TeamRuleLayer>, WenlanError> {
    let Some(manifest) = &list.rules else {
        return Ok(None);
    };
    if manifest.page_id != page_id(&manifest.team.id, manifest.project.as_ref())
        || !list.files.contains(&manifest.file)
    {
        return Err(validation("invalid team Rules manifest"));
    }
    match &manifest.project {
        None if link.space == SPACE => {}
        Some(project)
            if project.space == link.space
                && link.space != SPACE
                && version::is_safe_id(&project.space_id)
                && project.repo_id.as_deref().is_none_or(is_sha)
                && link
                    .space_id
                    .as_ref()
                    .is_none_or(|id| id == &project.space_id) =>
        {
            check_markdown(&project.space)?
        }
        _ => {
            return Err(validation(
                "the pulled Rules scope does not match this Space",
            ))
        }
    }
    let mut parts = manifest.file.split('/');
    let (
        Some(version::MEMBERS_DIR),
        Some(member),
        Some(version::PAGES_DIR),
        Some(id),
        Some(name),
        None,
    ) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    )
    else {
        return Err(validation("invalid team Rules version path"));
    };
    if !version::is_safe_id(member) {
        return Err(validation("invalid team Rules version path"));
    }
    let rules = version::parse(name, bytes)?;
    if id != manifest.page_id || rules.meta.author.member != member {
        return Err(validation(
            "the pulled Rules version does not match the manifest",
        ));
    }
    check_approved(&rules, id)?;
    check_skills(manifest.project.is_some(), &manifest.skills)?;
    let mut layer = layer(
        &manifest.team,
        manifest.project.clone(),
        &rules,
        now(),
        manifest.skills.clone(),
    )?;
    if !manifest.proposal_decisions.keys().all(|id| is_sha(id)) {
        return Err(validation("invalid team Rules proposal decision"));
    }
    layer
        .proposal_decisions
        .clone_from(&manifest.proposal_decisions);
    Ok(Some(layer))
}

/// Queue edits to the last approved layer for the next shared Space push.
pub fn queue_proposal(
    settings_path: &Path,
    layer_id: &str,
    revision: &str,
    markdown: &str,
    kind: version::AuthorKind,
) -> Result<String, WenlanError> {
    let (folder, id, member) = proposal_target(settings_path, layer_id, revision)?;
    write_proposal(&folder, &id, &member, kind, revision, markdown, &now())
}

fn proposal_target(
    settings_path: &Path,
    layer_id: &str,
    revision: &str,
) -> Result<(PathBuf, String, String), WenlanError> {
    let file = team::read_team(&team_path(settings_path))?;
    for space in readable_scope_names(&file, settings_path)? {
        if let Some(hosted) = scope_rules_in(&file, settings_path, &space)?.filter(|hosted| {
            if hosted.project.is_some() {
                hosted.page_id == layer_id
            } else {
                hosted.info.id == layer_id
            }
        }) {
            let owner = hosted_owner(settings_path)?
                .ok_or_else(|| WenlanError::NotFound("the hosted team owner".into()))?;
            return Ok((hosted.folder, hosted.page_id, owner));
        }
    }
    let (host, share) = shared_space::team_rule_proposal_target(settings_path, layer_id, revision)?;
    let id = if host.space == SPACE {
        page_id(layer_id, None)
    } else {
        layer_id.to_string()
    };
    let folder = shared_space::folder_for(&shared_space::Scope::Space(host.space), &share.folder);
    Ok((folder, id, share.member_id))
}

/// The queued file is recorded with the answer so a revoked layer can still
/// retire its proposal after a refusal or local file removal.
pub fn queued_proposal_path(
    settings_path: &Path,
    layer_id: &str,
    revision: &str,
    proposal: &str,
) -> Result<PathBuf, WenlanError> {
    if proposal.len() != 64 || !proposal.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(validation("invalid queued Rules proposal"));
    }
    let (folder, id, member) = proposal_target(settings_path, layer_id, revision)?;
    Ok(folder
        .join(version::MEMBERS_DIR)
        .join(member)
        .join(version::PROPOSALS_DIR)
        .join(id)
        .join(version::version_file_name(proposal)))
}

/// Retire the exact queued version even when its layer is no longer granted.
pub fn retire_queued_proposal_at(
    path: &Path,
    revision: &str,
    proposal: &str,
) -> Result<(), WenlanError> {
    let name = version::version_file_name(proposal);
    let id = path
        .parent()
        .and_then(Path::file_name)
        .and_then(|id| id.to_str())
        .filter(|id| version::is_safe_id(id))
        .ok_or_else(|| validation("invalid queued Rules proposal path"))?;
    let member = path
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .and_then(|member| member.to_str())
        .filter(|member| version::is_safe_id(member))
        .ok_or_else(|| validation("invalid queued Rules proposal path"))?;
    if path.file_name().and_then(|name| name.to_str()) != Some(name.as_str())
        || path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some(version::PROPOSALS_DIR)
        || path
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
            != Some(version::MEMBERS_DIR)
    {
        return Err(validation("invalid queued Rules proposal path"));
    }
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let queued = version::parse(&name, &bytes)?;
    if queued.sha != proposal
        || queued.page.id.as_deref() != Some(id)
        || queued.meta.author.member != member
        || queued.meta.author.kind != version::AuthorKind::Unknown
        || queued.meta.parent.as_deref() != Some(revision)
        || !queued.meta.proposal
    {
        return Err(validation(
            "queued Rules proposal changed before it could be retired",
        ));
    }
    std::fs::remove_file(path)?;
    Ok(())
}

pub(crate) fn write_proposal(
    folder: &Path,
    id: &str,
    member: &str,
    kind: version::AuthorKind,
    revision: &str,
    markdown: &str,
    timestamp: &str,
) -> Result<String, WenlanError> {
    let markdown = markdown.replace("\r\n", "\n").replace('\r', "\n");
    check_markdown(&markdown)?;
    let mut meta = metadata(
        &markdown,
        Some(revision.to_string()),
        member,
        kind,
        timestamp,
    );
    meta.proposal = true;
    let text = version::render(&new_page(id, &markdown), &meta);
    let name = version::version_file_name(&version::sha256_hex(text.as_bytes()));
    let proposal = version::parse(&name, text.as_bytes())?;
    check_proposal(&proposal, id, member, text.as_bytes())?;
    // A matching offer the owner already decided does not stand in for this
    // one: sent again after Not now, it waits for the owner afresh.
    let history = version::read_page(folder, id);
    if let Some(existing) = history.proposals.get(id).into_iter().flatten().find(|old| {
        old.meta.author == proposal.meta.author
            && old.meta.parent == proposal.meta.parent
            && old.meta.body_digest == proposal.meta.body_digest
            && !already_decided(&history, id, &old.sha)
    }) {
        return Ok(existing.sha.clone());
    }
    version::write_file(folder, member, version::PROPOSALS_DIR, id, &text).map(|(sha, _)| sha)
}

fn check_proposal(
    proposal: &version::PageVersion,
    id: &str,
    member: &str,
    bytes: &[u8],
) -> Result<(), WenlanError> {
    let meta = &proposal.meta;
    let body = &proposal.page.body;
    check_markdown(body)?;
    if bytes.len() > remote::MAX_VERSION_BYTES
        || meta.author.member != member
        || meta.author.agent.is_some()
        || !meta.parent.as_deref().is_some_and(is_sha)
        || chrono::DateTime::parse_from_rfc3339(&meta.ts).is_err()
        || !meta.merged.is_empty()
        || meta.archived
        || !meta.locked
        || !meta.proposal
        || meta.decides.is_some()
        || meta.device.is_some()
        || version::render(&new_page(id, body), meta).as_bytes() != bytes
    {
        return Err(validation("invalid team Rules proposal"));
    }
    Ok(())
}

fn active_member(file: &TeamFile, member: &str, space: &str) -> Result<Member, ReviewError> {
    file.members
        .iter()
        .find(|entry| entry.id == member && entry.is_active() && entry.access(space).is_some())
        .cloned()
        .ok_or(ReviewError::Forbidden)
}

/// Receive a member's proposal through the same endpoint as ordinary shared versions.
/// A Read grant can submit this kind of file alone. Only the authority writes approved versions.
pub fn receive_proposal(
    team_path: &Path,
    settings_path: &Path,
    member: &str,
    space: &str,
    id: &str,
    name: &str,
    bytes: &[u8],
) -> Result<bool, ReviewError> {
    let _authority = authority_lock(team_path)?;
    let file = team::read_team(team_path)?;
    let hosted = hosted_rules_in(&file, settings_path, space)?
        .filter(|hosted| hosted.page_id == id)
        .ok_or(ReviewError::NotConfigured)?;
    active_member(&file, member, space)?;
    let proposal = version::parse(name, bytes)?;
    check_proposal(&proposal, id, member, bytes)?;
    let _lock = hosted.lock()?;
    let text = std::str::from_utf8(bytes)
        .map_err(|_| validation("the team Rules proposal is not text"))?;
    Ok(version::write_file(&hosted.folder, member, version::PROPOSALS_DIR, id, text)?.1)
}

pub(crate) fn approved_proposal(version: &version::PageVersion) -> Option<&str> {
    version
        .page
        .other
        .get(ACCEPTS)?
        .as_str()
        .filter(|sha| is_sha(sha))
}

fn decisions_for(
    history: &version::FolderRead,
    page: &str,
    member: &str,
) -> BTreeMap<String, bool> {
    let submitted: HashSet<_> = history
        .proposals
        .get(page)
        .into_iter()
        .flatten()
        .filter(|proposal| proposal.meta.author.member == member)
        .map(|proposal| proposal.sha.as_str())
        .collect();
    history
        .decisions
        .get(page)
        .into_iter()
        .flatten()
        .filter_map(|decision| {
            let decision = decision.meta.decides.as_ref()?;
            Some((decision.proposal.as_str(), decision.accepted))
        })
        .chain(
            history
                .pages
                .get(page)
                .into_iter()
                .flatten()
                .filter_map(|version| Some((approved_proposal(version)?, true))),
        )
        .filter(|(proposal, _)| submitted.contains(proposal))
        .map(|(proposal, accepted)| (proposal.to_owned(), accepted))
        .collect()
}

fn already_decided(history: &version::FolderRead, page: &str, proposal: &str) -> bool {
    history
        .decisions
        .get(page)
        .into_iter()
        .flatten()
        .any(|decision| {
            decision
                .meta
                .decides
                .as_ref()
                .is_some_and(|decision| decision.proposal == proposal)
        })
        || history
            .pages
            .get(page)
            .into_iter()
            .flatten()
            .any(|version| approved_proposal(version) == Some(proposal))
}

fn proposals(hosted: &HostedRules) -> Vec<TeamRulesProposal> {
    pending_with_kind(hosted)
        .into_iter()
        .map(|(proposal, _)| proposal)
        .collect()
}

fn pending_with_kind(hosted: &HostedRules) -> Vec<(TeamRulesProposal, version::AuthorKind)> {
    let history = hosted.history();
    let mut pending: Vec<_> = history
        .proposals
        .get(&hosted.page_id)
        .into_iter()
        .flatten()
        .filter(|proposal| !already_decided(&history, &hosted.page_id, &proposal.sha))
        .filter_map(|proposal| {
            check_markdown(&proposal.page.body).ok()?;
            Some((
                TeamRulesProposal {
                    id: proposal.sha.clone(),
                    author: proposal.meta.author.member.clone(),
                    markdown: proposal.page.body.clone(),
                    base: proposal.meta.parent.clone()?,
                    proposed_at: proposal.meta.ts.clone(),
                },
                proposal.meta.author.kind,
            ))
        })
        .collect();
    pending.sort_by(|(a, _), (b, _)| (&a.proposed_at, &a.id).cmp(&(&b.proposed_at, &b.id)));
    pending
}

fn review_authority(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
    person: Option<(&str, CredentialKind)>,
) -> Result<(HostedRules, Member), ReviewError> {
    let file = team::read_team(team_path)?;
    let member = match person {
        Some((member, CredentialKind::BrowserSession)) => active_member(&file, member, space)?,
        Some(_) => return Err(ReviewError::Forbidden),
        None => file
            .members
            .iter()
            .find(|member| member.role == TeamRole::Owner && member.is_active())
            .cloned()
            .ok_or(ReviewError::Forbidden)?,
    };
    if member.access(space) != Some(TeamAccess::Write) {
        return Err(ReviewError::Forbidden);
    }
    // Members offer; only the owner or an admin decides. Write on the
    // Space alone no longer lets a signed-in member decide here.
    if member.role != TeamRole::Owner && !member.is_admin() {
        return Err(ReviewError::Forbidden);
    }
    // The team listener serves hosted Spaces only; library Rules stay on
    // the host's own loopback daemon.
    let hosted = if person.is_some() {
        hosted_rules_in(&file, settings_path, space)?
    } else {
        scope_rules_in(&file, settings_path, space)?
    };
    Ok((hosted.ok_or(ReviewError::NotConfigured)?, member))
}

/// Lists proposals for a person signed in to the team listener.
pub fn pending_proposals(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
    member: &str,
    credential: CredentialKind,
) -> Result<Vec<TeamRulesProposal>, ReviewError> {
    let _authority = authority_lock(team_path)?;
    let (hosted, _) =
        review_authority(team_path, settings_path, space, Some((member, credential)))?;
    Ok(proposals(&hosted))
}

/// Decides through the team listener. A legacy bearer is also usable by AI tools.
pub fn decide_proposal(
    team_path: &Path,
    settings_path: &Path,
    space: &str,
    member: &str,
    credential: CredentialKind,
    proposal: &str,
    accept: bool,
) -> Result<(), ReviewError> {
    let _authority = authority_lock(team_path)?;
    let (hosted, member) =
        review_authority(team_path, settings_path, space, Some((member, credential)))?;
    decide(&hosted, &member.id, proposal, accept)
}

/// Call only after authenticating the person on the team host's loopback daemon.
pub fn local_proposals(settings_path: &Path) -> Result<Vec<TeamRulesProposal>, ReviewError> {
    local_space_proposals(settings_path, SPACE)
}

/// Call only after authenticating the person on the team host's loopback daemon.
pub fn local_space_proposals(
    settings_path: &Path,
    space: &str,
) -> Result<Vec<TeamRulesProposal>, ReviewError> {
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let (hosted, _) = review_authority(&team_path, settings_path, space, None)?;
    Ok(proposals(&hosted))
}

/// Call only after authenticating the person on the team host's loopback daemon.
pub fn update_hosted_rules(
    settings_path: &Path,
    space: &str,
    markdown: &str,
) -> Result<String, ReviewError> {
    check_markdown(markdown)?;
    ensure_hosted_master(settings_path, space)?;
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let (hosted, owner) = review_authority(&team_path, settings_path, space, None)?;
    let _lock = hosted.lock()?;
    let head = hosted.head()?.ok_or(ReviewError::NotConfigured)?;
    if head.page.body == markdown {
        return Err(validation("the proposed Rules are already approved").into());
    }
    write_proposal(
        &hosted.folder,
        &hosted.page_id,
        &owner.id,
        version::AuthorKind::Person,
        &head.sha,
        markdown,
        &now(),
    )
    .map_err(Into::into)
}

/// Call only after authenticating the person on the team host's loopback daemon.
pub fn decide_local_proposal(
    settings_path: &Path,
    proposal: &str,
    accept: bool,
) -> Result<(), ReviewError> {
    decide_local_space_proposal(settings_path, SPACE, proposal, accept)
}

/// Call only after authenticating the person on the team host's loopback daemon.
pub fn decide_local_space_proposal(
    settings_path: &Path,
    space: &str,
    proposal: &str,
    accept: bool,
) -> Result<(), ReviewError> {
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let (hosted, owner) = review_authority(&team_path, settings_path, space, None)?;
    decide(&hosted, &owner.id, proposal, accept)
}

/// Makes the empty team-wide and Space Rules pages of a library Space on
/// the team host. Each page is seeded only while it has no version, so a
/// repeat changes nothing. A name with a hosted Space folder is left to
/// its folder's own master.
pub fn ensure_library_masters(settings_path: &Path, space: &str) -> Result<(), WenlanError> {
    let team_path = team_path(settings_path);
    if !team_path.is_file() || team::hosted_folder(settings_path, space)?.is_some() {
        return Ok(());
    }
    let file = team::read_team(&team_path)?;
    let Some(info) = file.info().filter(|info| version::is_safe_id(&info.id)) else {
        return Ok(());
    };
    if space != SPACE
        && !team_library::groups_in(&team_path, &file)?
            .iter()
            .any(|group| group.name == space)
    {
        return Ok(());
    }
    if team::hosted_folder(settings_path, SPACE)?.is_none() {
        if let Some(dir) = team_library::team_dir(&team_path, &info.id) {
            fs::create_dir_all(dir.join("rules").join(SPACE))?;
        }
    }
    ensure_hosted_master(settings_path, SPACE)?;
    if space != SPACE {
        ensure_hosted_master(settings_path, space)?;
    }
    Ok(())
}

/// Call only after authenticating the person on the team host's loopback daemon.
/// Proposes new text for the team-wide (`everyone`) or a Space's Rules page.
pub fn host_propose(
    settings_path: &Path,
    space: &str,
    markdown: &str,
) -> Result<String, ReviewError> {
    check_markdown(markdown)?;
    ensure_library_masters(settings_path, space)?;
    update_hosted_rules(settings_path, space, markdown)
}

/// Call only after authenticating the person on the team host's loopback daemon.
/// Every pending change to a Rules page this host keeps, oldest first.
pub fn host_proposals(settings_path: &Path) -> Result<Vec<TeamRulesHostProposal>, ReviewError> {
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let file = team::read_team(&team_path)?;
    let owner = host_owner(&file)?;
    let pages = host_pages(&file, settings_path)?;
    Ok(review_list(&file, pages, &owner.id))
}

/// Every Rules page this host keeps, by its place's name.
fn host_pages(
    file: &TeamFile,
    settings_path: &Path,
) -> Result<Vec<(String, HostedRules)>, WenlanError> {
    let mut pages = Vec::new();
    for space in host_scope_names(file, settings_path)? {
        if let Some(hosted) = scope_rules_in(file, settings_path, &space)? {
            pages.push((space, hosted));
        }
    }
    Ok(pages)
}

/// The pending changes on `pages`, oldest first, as `decider` (the owner,
/// or an admin) sees them: `by_owner` marks the decider's own change.
fn review_list(
    file: &TeamFile,
    pages: Vec<(String, HostedRules)>,
    decider: &str,
) -> Vec<TeamRulesHostProposal> {
    let mut all = Vec::new();
    for (space, hosted) in pages {
        // A page whose approved version cannot be read makes every change
        // to it stale: none can be accepted until it can.
        let head = hosted.head().ok().flatten();
        let approved = head
            .as_ref()
            .map(|head| head.page.body.as_str())
            .unwrap_or_default();
        for (proposal, kind) in pending_with_kind(&hosted) {
            let author_name = matches!(kind, version::AuthorKind::Person | version::AuthorKind::Ai)
                .then(|| {
                    file.members
                        .iter()
                        .find(|member| member.id == proposal.author)
                        .map(|member| member.name.clone())
                })
                .flatten();
            all.push(TeamRulesHostProposal {
                space: space.clone(),
                author_name,
                by_ai_tool: kind == version::AuthorKind::Ai,
                by_owner: kind == version::AuthorKind::Person && proposal.author == decider,
                stale: head.as_ref().map(|head| head.sha.as_str()) != Some(proposal.base.as_str()),
                changes: group_changes(approved, &proposal.markdown),
                team: None,
                proposal,
            });
        }
    }
    all.sort_by(|a, b| {
        (&a.proposal.proposed_at, &a.proposal.id).cmp(&(&b.proposal.proposed_at, &b.proposal.id))
    });
    all
}

/// The member `reader` acts for, when they may decide offered changes to
/// the team's Rules: the owner, or an admin. The team listener asks the
/// permission rules first; this is checked again under the authority lock,
/// against the team file as it is now.
fn governor(file: &TeamFile, reader: &team_library::Reader) -> Result<Member, ReviewError> {
    file.members
        .iter()
        .find(|member| {
            member.id == reader.actor()
                && member.is_active()
                && (member.role == TeamRole::Owner || member.is_admin())
        })
        .cloned()
        .ok_or(ReviewError::Forbidden)
}

/// The Rules pages `reader` may read, by place: the ones an admin decides
/// on. A page they may not read is left out, as for their own offers.
fn governed_pages(
    file: &TeamFile,
    settings_path: &Path,
    reader: &team_library::Reader,
) -> Result<Vec<(String, HostedRules)>, WenlanError> {
    Ok(host_scope_names(file, settings_path)?
        .into_iter()
        .filter_map(|space| {
            readable_page(file, settings_path, reader, &space).map(|hosted| (space, hosted))
        })
        .collect())
}

/// Call only for a member the team listener authenticated and found to
/// govern the team's Rules, with their team-library `reader`. Every pending
/// change on the Rules pages they may read, oldest first. Anyone but the
/// owner or an admin is refused.
pub fn member_review(
    settings_path: &Path,
    reader: &team_library::Reader,
) -> Result<Vec<TeamRulesHostProposal>, ReviewError> {
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let file = team::read_team(&team_path)?;
    let decider = governor(&file, reader)?;
    let pages = governed_pages(&file, settings_path, reader)?;
    Ok(review_list(&file, pages, &decider.id))
}

/// Call only for a member the team listener authenticated and found to
/// govern the team's Rules, with their team-library `reader`. Decides the
/// pending change `proposal` on a Rules page they may read, recorded as
/// theirs. A change on a page they may not read is not found.
pub fn member_decide(
    settings_path: &Path,
    reader: &team_library::Reader,
    proposal: &str,
    accept: bool,
) -> Result<TeamRulesHostDecision, ReviewError> {
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let file = team::read_team(&team_path)?;
    let decider = governor(&file, reader)?;
    let pages = governed_pages(&file, settings_path, reader)?;
    decide_among(settings_path, pages, &decider.id, proposal, accept)
}

pub const UNBOUND_SPACE_NOTE: &str =
    "accepted; not in any repository's tool files yet — bind a repository to this Space";
pub const NO_ORIGIN_NOTE: &str = "accepted; the repository bound to this Space has no git origin remote, so team Rules cannot be written there yet — add a remote, then run `wenlan repo rules-checkout`";

/// Call only after authenticating the person on the team host's loopback daemon.
/// Decides the pending change `proposal`, wherever on this host it waits.
pub fn host_decide(
    settings_path: &Path,
    proposal: &str,
    accept: bool,
) -> Result<TeamRulesHostDecision, ReviewError> {
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let file = team::read_team(&team_path)?;
    let owner = host_owner(&file)?;
    let pages = host_pages(&file, settings_path)?;
    decide_among(settings_path, pages, &owner.id, proposal, accept)
}

/// Decides the pending change `proposal` on whichever of `pages` holds it,
/// as `member`. The caller holds the authority lock.
fn decide_among(
    settings_path: &Path,
    pages: Vec<(String, HostedRules)>,
    member: &str,
    proposal: &str,
    accept: bool,
) -> Result<TeamRulesHostDecision, ReviewError> {
    let (space, hosted) = pages
        .into_iter()
        .find(|(_, hosted)| {
            hosted
                .history()
                .proposals
                .get(&hosted.page_id)
                .is_some_and(|versions| versions.iter().any(|version| version.sha == proposal))
        })
        .ok_or_else(|| WenlanError::NotFound("team Rules proposal".into()))?;
    decide(&hosted, member, proposal, accept)?;
    let note = if accept {
        accepted_note(settings_path, &space, &hosted)
    } else {
        None
    };
    Ok(TeamRulesHostDecision {
        space,
        accepted: accept,
        note,
        replaced: false,
    })
}

/// What an accept on a Space's `hosted` page says when its Rules reach no
/// repository's tool files; `None` when they do, and for the team-wide
/// page.
fn accepted_note(settings_path: &Path, space: &str, hosted: &HostedRules) -> Option<String> {
    // The team-wide Rules reach each teammate's own tool files
    // (UX-RULE-SHARE-3), not a repository: nothing to say about them.
    let project = hosted.project.as_ref()?;
    let delivered = renders_in_a_checkout(hosted).unwrap_or_else(|error: WenlanError| {
        // The decision is recorded; only the note about it is unknown.
        log::warn!("[rulesync-team] could not tell where accepted Rules go: {error}");
        true
    });
    (!delivered).then(|| {
        let bound_without_origin = project.repo_id.is_none()
            && repo_wiki::binding_at(&settings_path.with_file_name("repo-wiki.json"), space)
                .ok()
                .flatten()
                .is_some_and(|binding| binding.remote_url.as_deref().is_none_or(str::is_empty));
        if bound_without_origin {
            NO_ORIGIN_NOTE
        } else {
            UNBOUND_SPACE_NOTE
        }
        .to_string()
    })
}

fn host_owner(file: &TeamFile) -> Result<Member, ReviewError> {
    file.members
        .iter()
        .find(|member| member.role == TeamRole::Owner && member.is_active())
        .cloned()
        .ok_or(ReviewError::Forbidden)
}

fn decide(hosted: &HostedRules, member: &str, id: &str, accept: bool) -> Result<(), ReviewError> {
    let _lock = hosted.lock()?;
    decide_locked(hosted, member, id, accept)
}

/// [`decide`] for a caller that already holds `hosted`'s page lock.
fn decide_locked(
    hosted: &HostedRules,
    member: &str,
    id: &str,
    accept: bool,
) -> Result<(), ReviewError> {
    let history = hosted.history();
    let page_id = &hosted.page_id;
    if already_decided(&history, page_id, id) {
        return Err(
            WenlanError::Conflict("this team Rules proposal was already decided".into()).into(),
        );
    }
    let proposal = history
        .proposals
        .get(page_id)
        .into_iter()
        .flatten()
        .find(|proposal| proposal.sha == id)
        .ok_or_else(|| WenlanError::NotFound("team Rules proposal".into()))?;
    let head = approved_head(&history, page_id)?.ok_or(ReviewError::NotConfigured)?;
    let (mut page, mut meta) = if accept {
        if proposal.meta.parent.as_deref() != Some(head.sha.as_str()) {
            return Err(WenlanError::Conflict(
                "the approved Rules changed; review the change against the new version".into(),
            )
            .into());
        }
        check_markdown(&proposal.page.body)?;
        // A locked rule stays on the page until it is unlocked; its text
        // may change.
        if let Some(heading) = locks::removed_lock(hosted, &head.page.body, &proposal.page.body)? {
            return Err(ReviewError::LockedRuleRemoved(heading));
        }
        (
            new_page(page_id, &proposal.page.body),
            metadata(
                &proposal.page.body,
                Some(head.sha.clone()),
                member,
                version::AuthorKind::Person,
                &now(),
            ),
        )
    } else {
        (
            new_page(page_id, ""),
            metadata("", None, member, version::AuthorKind::Person, &now()),
        )
    };
    if accept {
        page.other.insert(
            serde_yaml::Value::String(ACCEPTS.into()),
            serde_yaml::Value::String(id.to_string()),
        );
    } else {
        meta.decides = Some(version::Decides {
            proposal: id.to_string(),
            accepted: false,
        });
    }
    let text = version::render(&page, &meta);
    version::write_file(
        &hosted.folder,
        member,
        version::file_kind(&meta),
        page_id,
        &text,
    )?;
    if accept {
        locks::drop_orphans(hosted, &page.body);
    }
    Ok(())
}

// ── One of the person's own rule groups, shared with the team ──────────

/// A group of rules as a tile on the Rules page shows it: the text under
/// one `##` heading (or before the first heading), with comments left out.
/// The same reading as `ruleGroups` in
/// `app/ui/components/memory/skills/RulesStoreList.tsx`; both are held to
/// `tests/fixtures/rule_groups/cases.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleGroup {
    pub heading: Option<String>,
    pub body: String,
    pub rules: usize,
}

/// A group as read, with the bytes of the original text it spans: from its
/// heading line to the next heading line, or the end.
#[derive(Debug)]
struct ScannedGroup {
    heading: Option<String>,
    lines: Vec<String>,
    rules: usize,
    start: usize,
    end: usize,
}

/// A text read into groups, and whether it ends inside a comment or a code
/// block that was never closed (which takes in everything after it).
struct Scanned {
    groups: Vec<ScannedGroup>,
    open_comment: bool,
    open_fence: bool,
}

impl ScannedGroup {
    fn shown(&self) -> RuleGroup {
        RuleGroup {
            heading: self.heading.clone(),
            body: self.lines.join("\n").trim_matches(js_space).to_string(),
            rules: self.rules,
        }
    }
}

/// JavaScript's `\s`, which the tile reading uses.
fn js_space(c: char) -> bool {
    c == '\u{feff}' || (c.is_whitespace() && c != '\u{85}')
}

/// Each line of `raw` (ended by `\r\n`, `\r` or `\n`) with the byte it
/// starts at.
fn raw_lines(raw: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut start = 0;
    let bytes = raw.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\n' => {
                lines.push((start, &raw[start..at]));
                at += 1;
                start = at;
            }
            b'\r' => {
                lines.push((start, &raw[start..at]));
                at += if bytes.get(at + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                start = at;
            }
            _ => at += 1,
        }
    }
    lines.push((start, &raw[start..]));
    lines
}

/// `line` with its comments (`<!-- … -->`) taken out; `open` says whether a
/// comment is open at its start, and is left saying so at its end.
fn without_comments(line: &str, open: &mut bool) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        if *open {
            let Some(end) = rest.find("-->") else {
                return out;
            };
            rest = &rest[end + 3..];
            *open = false;
        }
        let Some(start) = rest.find("<!--") else {
            out.push_str(rest);
            return out;
        };
        out.push_str(&rest[..start]);
        rest = &rest[start + 4..];
        *open = true;
    }
}

/// The lines a reader sees, each with the byte of `raw` it starts at. As in
/// Markdown, a code block wins: its lines are kept whole, a `<!--` in them
/// included. Outside one, comments are taken out, and the text on either
/// side of a comment across lines reads as one line.
fn visible_lines(raw: &str) -> (Vec<(usize, String)>, bool) {
    let mut lines = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    let mut comment = false;
    let mut joining: Option<(usize, String)> = None;
    for (start, line) in raw_lines(raw) {
        if fence.is_some() {
            if fence_marker(line).is_some_and(|(found, count)| {
                fence.is_some_and(|(mark, length)| found == mark && count >= length)
            }) {
                fence = None;
            }
            lines.push((start, line.to_string()));
            continue;
        }
        let (from, mut text) = joining.take().unwrap_or((start, String::new()));
        text.push_str(&without_comments(line, &mut comment));
        if comment {
            joining = Some((from, text));
            continue;
        }
        fence = fence_marker(&text);
        lines.push((from, text));
    }
    if let Some(line) = joining {
        lines.push(line);
    }
    (lines, comment)
}

/// The run of three or more backticks or tildes that opens or closes a fence.
fn fence_marker(line: &str) -> Option<(char, usize)> {
    let rest = line.trim_start_matches(js_space);
    let first = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let count = rest.chars().take_while(|c| *c == first).count();
    (count >= 3).then_some((first, count))
}

fn heading_of(line: &str) -> Option<String> {
    let rest = line.strip_prefix("##")?;
    if !rest.starts_with(js_space) {
        return None;
    }
    let text = rest.trim_start_matches(js_space);
    if text.contains(['\u{2028}', '\u{2029}']) {
        return None;
    }
    Some(text.trim_end_matches(js_space).to_string())
}

fn is_title(line: &str) -> bool {
    line.strip_prefix('#')
        .is_some_and(|rest| rest.starts_with(js_space))
}

fn is_rule(line: &str) -> bool {
    let rest = line.trim_start_matches(js_space);
    let rest = if let Some(after) = rest.strip_prefix(['-', '*', '+']) {
        after
    } else {
        let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        match rest[digits..].strip_prefix(['.', ')']) {
            Some(after) if digits > 0 => after,
            _ => return false,
        }
    };
    rest.starts_with(js_space) && !rest.trim_start_matches(js_space).is_empty()
}

/// Every group in `raw`, empty ones included, with the bytes each spans.
fn scan_groups(raw: &str) -> Vec<ScannedGroup> {
    scan(raw).groups
}

fn scan(raw: &str) -> Scanned {
    let (lines, open_comment) = visible_lines(raw);
    let mut groups = vec![ScannedGroup {
        heading: None,
        lines: Vec::new(),
        rules: 0,
        start: 0,
        end: raw.len(),
    }];
    let mut fence: Option<(char, usize)> = None;
    for (raw_start, line) in &lines {
        let (raw_start, line) = (*raw_start, line.as_str());
        let current = groups.last_mut().expect("the first group");
        let marker = fence_marker(line);
        if let Some((mark, length)) = fence {
            if marker.is_some_and(|(found, count)| found == mark && count >= length) {
                fence = None;
            }
            current.lines.push(line.to_string());
            continue;
        }
        if marker.is_some() {
            fence = marker;
            current.lines.push(line.to_string());
            continue;
        }
        if is_title(line) {
            continue;
        }
        if let Some(heading) = heading_of(line) {
            current.end = raw_start;
            groups.push(ScannedGroup {
                heading: Some(heading),
                lines: Vec::new(),
                rules: 0,
                start: raw_start,
                end: raw.len(),
            });
            continue;
        }
        if is_rule(line) {
            current.rules += 1;
        }
        current.lines.push(line.to_string());
    }
    Scanned {
        groups,
        open_comment,
        open_fence: fence.is_some(),
    }
}

/// The byte where each `#` or `##` heading starts as Markdown reads `text`
/// (CommonMark, no extensions), apart from the scan above: a group may be
/// cut out or added only where both agree.
fn markdown_headings(text: &str) -> (Vec<usize>, Vec<usize>) {
    use pulldown_cmark::{Event, HeadingLevel, Parser, Tag};
    let (mut titles, mut groups) = (Vec::new(), Vec::new());
    for (event, range) in Parser::new(text).into_offset_iter() {
        if let Event::Start(Tag::Heading { level, .. }) = event {
            match level {
                HeadingLevel::H1 => titles.push(range.start),
                HeadingLevel::H2 => groups.push(range.start),
                _ => {}
            }
        }
    }
    (titles, groups)
}

/// Whether the groups of `text` start exactly where Markdown's `##`
/// headings do, with no comment or code block left open.
fn splits_like_markdown(text: &str) -> bool {
    let scanned = scan(text);
    let starts: Vec<usize> = scanned
        .groups
        .iter()
        .filter(|group| group.heading.is_some())
        .map(|group| group.start)
        .collect();
    !scanned.open_comment && !scanned.open_fence && markdown_headings(text).1 == starts
}

/// The groups a Rules tile shows for `text`, in order.
pub fn rule_groups(text: &str) -> Vec<RuleGroup> {
    scan_groups(text)
        .iter()
        .map(ScannedGroup::shown)
        .filter(|group| !group.body.is_empty())
        .collect()
}

/// The locks of `locks` that hold on the received page `text`: the page
/// splits into groups the way Markdown reads it, and the lock's group
/// stands exactly once on it. Any other lock is left out (and logged), never
/// invented: its group stays an ordinary team rule (UX-RULE-SHARE-9).
pub fn locks_in_force(
    text: &str,
    locks: &[wenlan_types::team::TeamRuleLock],
) -> Vec<wenlan_types::team::TeamRuleLock> {
    if locks.is_empty() {
        return Vec::new();
    }
    if !splits_like_markdown(text) {
        log::warn!("[rulesync-team] a received page with locks does not split cleanly; its locks are left out");
        return Vec::new();
    }
    let groups = rule_groups(text);
    let mut seen = BTreeSet::new();
    locks
        .iter()
        .filter(|lock| {
            let there = groups
                .iter()
                .filter(|group| group.heading.as_deref() == Some(lock.heading.as_str()))
                .count()
                == 1;
            if !there {
                log::warn!(
                    "[rulesync-team] a received lock whose rule is not on its page is left out"
                );
            }
            there && seen.insert(lock.heading.clone())
        })
        .cloned()
        .collect()
}

/// Where the groups of `text` under the headings of [`locks_in_force`]
/// are, in order: each from its heading line to the next heading line (or
/// the end), so every span starts at the start of a line.
pub fn locked_spans(
    text: &str,
    locks: &[wenlan_types::team::TeamRuleLock],
) -> Vec<std::ops::Range<usize>> {
    let locks = locks_in_force(text, locks);
    if locks.is_empty() {
        return Vec::new();
    }
    let headings: BTreeSet<&str> = locks.iter().map(|lock| lock.heading.as_str()).collect();
    scan_groups(text)
        .into_iter()
        .filter(|group| {
            group
                .heading
                .as_deref()
                .is_some_and(|heading| headings.contains(heading))
                && !group.shown().body.is_empty()
        })
        .map(|group| group.start..group.end)
        .collect()
}

/// `text` (a received team Rules page) split into its open groups and its
/// locked ones ([`locked_spans`]), each in the page's order. Both parts are
/// whole groups of the page; nothing is added or lost.
pub fn split_locked(text: &str, locks: &[wenlan_types::team::TeamRuleLock]) -> (String, String) {
    let spans = locked_spans(text, locks);
    if spans.is_empty() {
        return (text.to_string(), String::new());
    }
    let (mut open, mut locked) = (String::new(), String::new());
    let mut at = 0;
    let push = |target: &mut String, part: &str| {
        if part.is_empty() {
            return;
        }
        if !target.is_empty() && !target.ends_with('\n') {
            target.push('\n');
        }
        target.push_str(part);
    };
    for span in spans {
        push(&mut open, &text[at..span.start]);
        push(&mut locked, &text[span.clone()]);
        at = span.end;
    }
    push(&mut open, &text[at..]);
    (open, locked)
}

/// Why sharing or taking back a rule group was refused; nothing was written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShareRefusal {
    /// No group in the person's rules has the heading.
    NotInYourRules,
    /// The person's rules have the heading more than once.
    RepeatedInYourRules,
    /// The group has no text under its heading.
    EmptyInYourRules,
    /// The group holds a line that looks like a password or key.
    LooksLikeKey,
    /// The group ends inside a code block it never closes, which would take
    /// in every rule after it on the team's page.
    OpenCodeInYourRules,
    /// Markdown reads the group's own text as more than one rule (a heading
    /// underlined with `=` or `-`, for one), so it cannot go as one.
    UncleanInYourRules,
    /// The group's text is not what the person saw when they said yes.
    RuleChanged,
    /// The team's page there already has the heading.
    AlreadyShared,
    /// The team's page there does not have the heading.
    NotShared,
    /// The team's page there has the heading more than once.
    RepeatedThere,
    /// A change to the team's page there waits for a decision.
    DecideFirst,
    /// The team's page there cannot be split into groups the way Markdown
    /// reads it (a fence or a comment left open, or a heading written
    /// another way), so a group added or taken away could change others.
    Unclean,
    /// The team's page there changed since the person read it.
    Changed,
    /// A version of the team's page there cannot be read yet (a cloud
    /// placeholder, or a file still arriving), so the newest is not known.
    Unreadable,
    /// The group is locked on the team's page there, so it is not taken
    /// off until it is unlocked.
    Locked,
}

impl ShareRefusal {
    /// The stable name a screen keys its own wording on.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotInYourRules => "not_in_your_rules",
            Self::RepeatedInYourRules => "repeated_in_your_rules",
            Self::EmptyInYourRules => "empty_in_your_rules",
            Self::LooksLikeKey => "looks_like_key",
            Self::OpenCodeInYourRules => "open_code_in_your_rules",
            Self::UncleanInYourRules => "unclean_in_your_rules",
            Self::RuleChanged => "rule_changed",
            Self::AlreadyShared => "already_shared",
            Self::NotShared => "not_shared",
            Self::RepeatedThere => "repeated_there",
            Self::DecideFirst => "decide_first",
            Self::Unclean => "unclean",
            Self::Changed => "changed",
            Self::Unreadable => "unreadable",
            Self::Locked => "locked_rule_removed",
        }
    }

    /// Whether the refusal is about the team's page rather than the request.
    pub fn is_conflict(self) -> bool {
        !matches!(
            self,
            Self::NotInYourRules
                | Self::RepeatedInYourRules
                | Self::EmptyInYourRules
                | Self::LooksLikeKey
                | Self::OpenCodeInYourRules
                | Self::UncleanInYourRules
        )
    }

    fn sentence(self, heading: &str, space: &str) -> String {
        // A heading that looks like a key is not repeated back.
        let name = if name_looks_secret(heading) {
            "That rule".to_string()
        } else {
            format!("\"{heading}\"")
        };
        let place = if space == SPACE {
            "everywhere".to_string()
        } else if name_looks_secret(space) {
            "in that Space".to_string()
        } else {
            format!("in \"{space}\"")
        };
        match self {
            Self::NotInYourRules => format!("{name} is not in your rules."),
            Self::RepeatedInYourRules => format!(
                "{name} appears more than once in your rules. Give each its own heading, then share it."
            ),
            Self::EmptyInYourRules => format!("{name} has no rules under it in your rules."),
            Self::LooksLikeKey => "That rule holds a line that looks like a password or key, so it is not shared.".to_string(),
            Self::OpenCodeInYourRules => format!(
                "Your rule {name} has a code block that is not closed, so it is not shared. Close the code block in your rules, then share it."
            ),
            Self::UncleanInYourRules => format!(
                "Wenlan cannot tell for sure where your rule {name} ends, so it is not shared. Check it for a line that Markdown reads as a heading (such as one underlined with = or -), or a code block or comment that is not closed."
            ),
            Self::RuleChanged => format!(
                "Your rule {name} changed since you looked at it, so nothing was shared. Look at it again, then share it once more."
            ),
            // Sharing again with other text updates the team's copy, so
            // this is only said when nothing would change.
            Self::AlreadyShared => {
                format!("The team's Rules {place} already have {name} as your rules have it, so nothing changed.")
            }
            Self::NotShared => format!("{name} is not shared with the team {place}."),
            Self::RepeatedThere => format!(
                "{name} appears more than once in the team's Rules {place}, so Wenlan cannot tell which one to change."
            ),
            Self::DecideFirst => format!(
                "A change to the team's Rules {place} is waiting. Decide the waiting change first."
            ),
            Self::Unclean => format!(
                "Wenlan cannot tell for sure where each rule starts in the team's Rules {place}, so {name} cannot be added or taken back on its own. Check them for a code block or comment that is not closed."
            ),
            Self::Changed => format!(
                "The team's Rules {place} changed since you opened them, so nothing was changed. Look at them again, then try once more."
            ),
            Self::Unreadable => format!(
                "Part of the team's Rules {place} is not on this computer yet (it may still be downloading), so nothing was changed. Try again once it has arrived."
            ),
            Self::Locked => format!(
                "{name} is locked in the team's Rules {place}, so it was not taken off. Unlock it first, then try again."
            ),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ShareError {
    #[error("{message}")]
    Refused {
        refusal: ShareRefusal,
        message: String,
    },
    #[error(transparent)]
    Review(#[from] ReviewError),
}

impl From<WenlanError> for ShareError {
    fn from(error: WenlanError) -> Self {
        Self::Review(error.into())
    }
}

fn refused(refusal: ShareRefusal, heading: &str, space: &str) -> ShareError {
    ShareError::Refused {
        refusal,
        message: refusal.sentence(heading, space),
    }
}

/// The team's Rules the host keeps, as the share picker reads them.
pub struct HostSharedRules {
    pub team: String,
    /// The team-wide page first, then each team Space with a Rules page.
    pub scopes: Vec<HostSharedScope>,
    /// The locks file could not be read: no page lists its locks.
    pub locks_unreadable: bool,
}

/// One Rules page the host keeps, as the person reads it before sharing.
pub struct HostSharedScope {
    pub space: String,
    /// The approved text ("" for a page with no rules yet).
    pub markdown: String,
    /// The approved version read (`None` while the page has none); a share
    /// or take-back names it, and is refused once the page moved on.
    pub head: Option<String>,
    /// A version of the page cannot be read yet (a cloud placeholder), so
    /// `markdown` and `head` may be behind; a change there is refused.
    pub unreadable: bool,
    /// The teammates' offers the owner accepted into the page, oldest
    /// first: what a share again may undo ([`replace::replacing`]).
    pub accepted: Vec<replace::AcceptedChange>,
    /// The groups on the approved text that are locked, as members get
    /// them (UX-RULE-SHARE-8); a heading locked twice is here once per copy.
    pub locked: Vec<wenlan_types::team::TeamRuleLock>,
    /// Locks kept for this page that do not hold for members, because the
    /// page no longer splits cleanly ([`locks_in_force`] leaves them out).
    pub inactive: Vec<wenlan_types::team::TeamRuleLock>,
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. The approved text of each Rules page this host keeps; changes
/// still waiting for a decision are not read.
pub fn host_shared_rules(settings_path: &Path) -> Result<HostSharedRules, ReviewError> {
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let owner = host_owner(&file)?;
    let info = file.info().ok_or(ReviewError::NotConfigured)?;
    // The owner still sees the rules when the locks cannot be read; the
    // listing says so, and a lock or unlock is refused until they can be.
    let (all_locks, locks_unreadable) = match locks::all_locks(settings_path) {
        Ok(all) => (all, false),
        Err(error) => {
            log::warn!("[rulesync-team] the locked rules could not be read: {error}");
            (Vec::new(), true)
        }
    };
    let mut scopes = Vec::new();
    for space in host_scope_names(&file, settings_path)? {
        let hosted = scope_rules_in(&file, settings_path, &space)?;
        // The team-wide page is made by the first share when it has none.
        if hosted.is_none() && space != SPACE {
            continue;
        }
        let (head, unreadable, accepted, (locked, inactive)) = match hosted {
            Some(hosted) => {
                let history = hosted.history();
                let head = approved_head(&history, &hosted.page_id)?.cloned();
                // Listed as locked only where a member's computer keeps it.
                let locked = head
                    .as_ref()
                    .map(|head| {
                        let body = &head.page.body;
                        let kept = locks::for_members(&all_locks, &file, &hosted, body);
                        let held = locks_in_force(body, &kept);
                        kept.into_iter()
                            .partition(|lock| held.iter().any(|held| held.heading == lock.heading))
                    })
                    .unwrap_or_default();
                (
                    head,
                    history.skipped > 0,
                    replace::accepted_changes(&file, &owner.id, &history, &hosted.page_id),
                    locked,
                )
            }
            None => (None, false, Vec::new(), (Vec::new(), Vec::new())),
        };
        let entry = HostSharedScope {
            space,
            markdown: head
                .as_ref()
                .map(|head| head.page.body.clone())
                .unwrap_or_default(),
            head: head.map(|head| head.sha),
            unreadable,
            accepted,
            locked,
            inactive,
        };
        if entry.space == SPACE {
            scopes.insert(0, entry);
        } else {
            scopes.push(entry);
        }
    }
    Ok(HostSharedRules {
        team: info.name.unwrap_or_default(),
        scopes,
        locks_unreadable,
    })
}

/// Call only for a member the team listener authenticated, with their
/// team-library `reader`. The team's approved Rules pages that member may
/// read: the team-wide page when they may read the team library as a whole
/// (a Space-only member may not), and the page of each team Space they may
/// read. Read access is enough. Changes waiting for a decision are never
/// read; a page with no rules (its empty first version, or one every rule
/// was taken off) is left out, and so is a page that cannot be read safely.
pub fn member_rules(
    settings_path: &Path,
    reader: &team_library::Reader,
) -> Result<TeamMemberRules, WenlanError> {
    let path = team_path(settings_path);
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let Some(info) = file.info() else {
        return Ok(member_rules_answer(
            String::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
            Vec::new(),
        ));
    };
    // A locks file that cannot be read sends nothing new: a page sent
    // without its locks would let each member's own rule win over it.
    let all_locks = locks::all_locks(settings_path)?;
    let mut scopes = Vec::new();
    let mut offers = Vec::new();
    let mut skill_scopes = Vec::new();
    for space in readable_scope_names(&file, settings_path)? {
        let Some(hosted) = readable_page(&file, settings_path, reader, &space) else {
            continue;
        };
        let space_id = hosted.project.as_ref().map(|project| &project.space_id);
        let history = hosted.history();
        let rules = match approved_head(&history, &hosted.page_id) {
            Ok(rules) => rules.cloned(),
            Err(error) => {
                log::warn!("[rulesync-team] a team Rules page is not sent to members: {error}");
                continue;
            }
        };
        offers.extend(own_offers(
            &history,
            &hosted,
            rules.as_ref(),
            reader.actor(),
            &space,
        ));
        // The skills the owner shared here go apart from the Rules page,
        // so a place with skills and no rules is never sent as an empty
        // Rules page (a computer on an older Wenlan would write one).
        let repo_id = hosted
            .project
            .as_ref()
            .and_then(|project| project.repo_id.clone());
        let skills =
            skills::member_skills(&file, settings_path, space_id.map_or(SPACE, String::as_str));
        if !skills.is_empty() {
            skill_scopes.push(TeamMemberSkillScope {
                space: space.clone(),
                space_id: space_id.cloned(),
                repo_id: repo_id.clone(),
                skills,
            });
        }
        let Some(rules) = rules
            .filter(|rules| !is_empty_seed(&hosted, rules) && !rules.page.body.trim().is_empty())
        else {
            continue;
        };
        let locked = locks::for_members(&all_locks, &file, &hosted, &rules.page.body);
        scopes.push(TeamMemberRulesScope {
            space,
            space_id: space_id.cloned(),
            repo_id,
            markdown: rules.page.body,
            revision: rules.sha,
            approved_at: Some(rules.meta.ts).filter(|ts| !ts.is_empty()),
            locked,
        });
    }
    let skill_offers = skills::offers::own_skill_offers(&file, settings_path, reader);
    Ok(member_rules_answer(
        info.name.unwrap_or_default(),
        scopes,
        offers,
        skill_scopes,
        skill_offers,
    ))
}

/// The Rules page for `space` (`everyone` or a team Space's name) when
/// `reader` may read it: the team-wide page needs the team library as a
/// whole, a Space's page that Space. A page that does not exist, cannot be
/// used, or may not be read is `None` alike.
fn readable_page(
    file: &TeamFile,
    settings_path: &Path,
    reader: &team_library::Reader,
    space: &str,
) -> Option<HostedRules> {
    let hosted = match scope_rules_in(file, settings_path, space) {
        Ok(hosted) => hosted?,
        Err(error) => {
            log::warn!("[rulesync-team] a team Rules page is not open to members: {error}");
            return None;
        }
    };
    let space_id = hosted
        .project
        .as_ref()
        .map(|project| project.space_id.as_str());
    reader.can_read(space_id).then_some(hosted)
}

/// `member`'s own offers on `hosted`'s page and where each stands, against
/// the page's approved version `head`.
fn own_offers(
    history: &version::FolderRead,
    hosted: &HostedRules,
    head: Option<&version::PageVersion>,
    member: &str,
    space: &str,
) -> Vec<TeamRulesOwnOffer> {
    let decided = decisions_for(history, &hosted.page_id, member);
    history
        .proposals
        .get(&hosted.page_id)
        .into_iter()
        .flatten()
        .filter(|proposal| offered_by(proposal, member))
        .map(|proposal| {
            let state = match decided.get(&proposal.sha) {
                Some(true) => TeamRulesOfferState::Accepted,
                Some(false) => TeamRulesOfferState::NotNow,
                None if proposal.meta.parent.as_deref() == head.map(|head| head.sha.as_str()) => {
                    TeamRulesOfferState::Open
                }
                None => TeamRulesOfferState::Stale,
            };
            TeamRulesOwnOffer {
                id: proposal.sha.clone(),
                space: space.to_string(),
                offered_at: proposal.meta.ts.clone(),
                state,
            }
        })
        .collect()
}

/// [`TeamMemberRules`] with the team-wide page first, then by Space name,
/// and its ETag: a digest of the team's name, each page's place and
/// approved version, its locks, and where each of the member's offers
/// stands, so a rename, a newly linked repository, a decision, a lock or an
/// unlock is news too.
fn member_rules_answer(
    team: String,
    mut scopes: Vec<TeamMemberRulesScope>,
    mut offers: Vec<TeamRulesOwnOffer>,
    mut skill_scopes: Vec<TeamMemberSkillScope>,
    mut skill_offers: Vec<wenlan_types::team::TeamSkillOwnOffer>,
) -> TeamMemberRules {
    scopes.sort_by(|a, b| {
        (a.space != SPACE, &a.space, &a.space_id).cmp(&(b.space != SPACE, &b.space, &b.space_id))
    });
    skill_scopes.sort_by(|a, b| {
        (a.space != SPACE, &a.space, &a.space_id).cmp(&(b.space != SPACE, &b.space, &b.space_id))
    });
    offers.sort_by(|a, b| (&a.offered_at, &a.id).cmp(&(&b.offered_at, &b.id)));
    skill_offers.sort_by(|a, b| (&a.offered_at, &a.id).cmp(&(&b.offered_at, &b.id)));
    let mut lines: Vec<String> = scopes
        .iter()
        .map(|scope| {
            format!(
                "{}\t{}\t{}\t{}",
                scope.space_id.as_deref().unwrap_or(SPACE),
                scope.space,
                scope.repo_id.as_deref().unwrap_or_default(),
                scope.revision
            )
        })
        .chain(scopes.iter().flat_map(|scope| {
            scope.locked.iter().map(|lock| {
                format!(
                    "lock\t{}\t{}\t{}\t{}\t{}",
                    scope.space_id.as_deref().unwrap_or(SPACE),
                    lock.heading,
                    lock.reason.as_str(),
                    lock.by.as_deref().unwrap_or_default(),
                    lock.at
                )
            })
        }))
        .chain(
            offers
                .iter()
                .map(|offer| format!("offer\t{}\t{}\t{:?}", offer.id, offer.space, offer.state)),
        )
        .chain(skill_scopes.iter().map(|place| {
            let skills: Vec<String> = place
                .skills
                .iter()
                .map(|skill| format!("{}={}", skill.name, skill.revision))
                .collect();
            format!(
                "skills\t{}\t{}\t{}\t{}",
                place.space_id.as_deref().unwrap_or(SPACE),
                place.space,
                place.repo_id.as_deref().unwrap_or_default(),
                skills.join(",")
            )
        }))
        .chain(skill_offers.iter().map(|offer| {
            format!(
                "skill-offer\t{}\t{}\t{}\t{:?}",
                offer.id, offer.name, offer.space, offer.state
            )
        }))
        .collect();
    lines.sort();
    lines.insert(0, team.clone());
    TeamMemberRules {
        team,
        etag: version::sha256_hex(lines.join("\n").as_bytes()),
        scopes,
        offers,
        skill_scopes,
        skill_offers,
    }
}

// ── A member offers a change to one of the team's Rules pages ──────────

/// Why a member's offer (or taking one back) was refused; nothing was
/// written.
#[derive(Debug, thiserror::Error)]
pub enum OfferError {
    #[error("{}", .0.error)]
    Refused(TeamRulesOfferRefusal),
    #[error(transparent)]
    Failed(#[from] WenlanError),
}

fn offer_refused(code: TeamRulesOfferCode, space: &str, current: Option<String>) -> OfferError {
    let place = if space == SPACE {
        "everywhere".to_string()
    } else if name_looks_secret(space) {
        "in that Space".to_string()
    } else {
        format!("in \"{space}\"")
    };
    let error = match code {
        TeamRulesOfferCode::NotFound => "There is no team Rules page there that you can read. Check the Space's name, or ask the team owner for access.".to_string(),
        TeamRulesOfferCode::Stale => format!("The team's Rules {place} changed since you read them, so your change was not sent. Read them again, then offer your change on the new version."),
        TeamRulesOfferCode::SameText => format!("Your text is already the team's Rules {place}, so there is nothing to offer. Change the text, then offer it."),
        TeamRulesOfferCode::LooksLikeKey => "Your change has a line that looks like a password or key, so it was not sent. Take that line out, then offer it again.".to_string(),
        TeamRulesOfferCode::Unreadable => format!("Part of the team's Rules {place} is not on the team server yet, so nothing was sent. Try again in a minute."),
        TeamRulesOfferCode::TooLarge => "Your change is larger than a team Rules page may be, so it was not sent. Make it shorter, then offer it again.".to_string(),
    };
    OfferError::Refused(TeamRulesOfferRefusal {
        code,
        error,
        current_revision: current.filter(|_| code == TeamRulesOfferCode::Stale),
    })
}

/// Call only for a member the team listener authenticated, with their
/// team-library `reader`. Records `offer` as a change waiting for the
/// owner's decision on the team-wide page (`everyone`, which needs the
/// team library as a whole) or a team Space's page the member may read;
/// read access is enough, and nothing changes before the owner accepts.
/// A page that does not exist and one the member may not read are refused
/// alike. `kind` is who made it: the member, or their AI tool. A newer
/// offer by the member on the same page replaces their earlier one still
/// waiting there; the same offer again answers the same id.
pub fn member_offer(
    settings_path: &Path,
    reader: &team_library::Reader,
    offer: &TeamRulesOffer,
    kind: version::AuthorKind,
) -> Result<TeamRulesOfferReceipt, OfferError> {
    let space = offer.space.as_str();
    let markdown = offer.markdown.replace("\r\n", "\n").replace('\r', "\n");
    let member = reader.actor();
    let path = team_path(settings_path);
    // An empty base is a page received with no version: as none.
    let base = offer.base.as_deref().filter(|base| !base.is_empty());
    // Before anything is made: the page is there, may be read, and is
    // still the version the member changed.
    let seed = {
        let _authority = authority_lock(&path)?;
        let file = team::read_team(&path)?;
        match readable_page(&file, settings_path, reader, space) {
            Some(hosted) => {
                let head = offer_head(&hosted, space)?;
                if !member_saw(head.as_ref(), base) {
                    return Err(offer_refused(
                        TeamRulesOfferCode::Stale,
                        space,
                        head.map(|head| head.sha),
                    ));
                }
                head.is_none()
            }
            // The team-wide page is made by the first change when it has none.
            None if space == SPACE && file.info().is_some() && reader.can_read(None) => {
                if base.is_some() {
                    return Err(offer_refused(TeamRulesOfferCode::Stale, space, None));
                }
                true
            }
            None => return Err(offer_refused(TeamRulesOfferCode::NotFound, space, None)),
        }
    };
    if offer_file_len(member, kind, &markdown) > remote::MAX_VERSION_BYTES {
        return Err(offer_refused(TeamRulesOfferCode::TooLarge, space, None));
    }
    if check_markdown(&markdown).is_err() {
        return Err(offer_refused(TeamRulesOfferCode::LooksLikeKey, space, None));
    }
    // A page with no version yet starts empty, so empty text offers nothing;
    // it is refused before that first version is made.
    if seed && markdown.trim().is_empty() {
        return Err(offer_refused(TeamRulesOfferCode::SameText, space, None));
    }
    if seed {
        // A page with no version yet gets its empty first one, as when the
        // owner proposes.
        ensure_library_masters(settings_path, space)?;
        ensure_hosted_master(settings_path, space)?;
    }
    let _authority = authority_lock(&path)?;
    let file = team::read_team(&path)?;
    let hosted = readable_page(&file, settings_path, reader, space)
        .ok_or_else(|| offer_refused(TeamRulesOfferCode::NotFound, space, None))?;
    let _lock = hosted.lock()?;
    let head = offer_head(&hosted, space)?;
    if !member_saw(head.as_ref(), base) {
        return Err(offer_refused(
            TeamRulesOfferCode::Stale,
            space,
            head.map(|head| head.sha),
        ));
    }
    let head = head.ok_or_else(|| offer_refused(TeamRulesOfferCode::Unreadable, space, None))?;
    if head.page.body.trim() == markdown.trim() {
        return Err(offer_refused(TeamRulesOfferCode::SameText, space, None));
    }
    let id = write_proposal(
        &hosted.folder,
        &hosted.page_id,
        member,
        kind,
        &head.sha,
        &markdown,
        &now(),
    )?;
    // The newer offer replaces the member's earlier ones still waiting on
    // this page.
    let history = hosted.history();
    for earlier in open_offers(&history, &hosted, member) {
        if earlier.sha != id {
            remove_offer(&hosted, member, &earlier.sha)?;
        }
    }
    Ok(TeamRulesOfferReceipt {
        id,
        space: space.to_string(),
    })
}

/// The size of the file an offer of `markdown` is stored as, at most: its
/// page ID and parent version have fixed lengths, and the stand-in time is
/// as long as a stored time can be, so this is known before the page's
/// version is.
fn offer_file_len(member: &str, kind: version::AuthorKind, markdown: &str) -> usize {
    let stand_in = "0".repeat(64);
    let longest_time = "2000-01-01T00:00:00.000000000+00:00";
    let mut meta = metadata(markdown, Some(stand_in.clone()), member, kind, longest_time);
    meta.proposal = true;
    version::render(
        &new_page(&format!("{ID_PREFIX}{stand_in}"), markdown),
        &meta,
    )
    .len()
}

/// Call only for a member the team listener authenticated, with their
/// team-library `reader`. Takes back the member's own offer `id` that still
/// waits for a decision, on a page they may read. Another member's offer,
/// a decided one and an unknown id are refused alike.
pub fn member_withdraw_offer(
    settings_path: &Path,
    reader: &team_library::Reader,
    id: &str,
) -> Result<TeamRulesOfferReceipt, OfferError> {
    let not_found = || {
        OfferError::Refused(TeamRulesOfferRefusal {
        code: TeamRulesOfferCode::NotFound,
        error: "You have no offer with that ID waiting for a decision. Check the ID against your offers, then try again.".to_string(),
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
    for space in readable_scope_names(&file, settings_path)? {
        let Some(hosted) = readable_page(&file, settings_path, reader, &space) else {
            continue;
        };
        let _lock = hosted.lock()?;
        let history = hosted.history();
        if open_offers(&history, &hosted, member).any(|offer| offer.sha == id) {
            remove_offer(&hosted, member, id)?;
            return Ok(TeamRulesOfferReceipt {
                id: id.to_string(),
                space,
            });
        }
    }
    Err(not_found())
}

/// The approved version of an offer's page, refused while a version of it
/// cannot be read: it could be newer than the one read here.
fn offer_head(
    hosted: &HostedRules,
    space: &str,
) -> Result<Option<version::PageVersion>, OfferError> {
    let history = hosted.history();
    if history.skipped > 0 {
        return Err(offer_refused(TeamRulesOfferCode::Unreadable, space, None));
    }
    Ok(approved_head(&history, &hosted.page_id)?.cloned())
}

/// `member`'s offers (by them or their AI tool) on `hosted`'s page still
/// waiting for a decision.
fn open_offers<'a>(
    history: &'a version::FolderRead,
    hosted: &'a HostedRules,
    member: &'a str,
) -> impl Iterator<Item = &'a version::PageVersion> + 'a {
    history
        .proposals
        .get(&hosted.page_id)
        .into_iter()
        .flatten()
        .filter(move |proposal| {
            offered_by(proposal, member)
                && !already_decided(history, &hosted.page_id, &proposal.sha)
        })
}

/// Whether `member` or their AI tool made `proposal`.
fn offered_by(proposal: &version::PageVersion, member: &str) -> bool {
    proposal.meta.author.member == member
        && matches!(
            proposal.meta.author.kind,
            version::AuthorKind::Person | version::AuthorKind::Ai
        )
}

/// Removes `member`'s offer file `sha` on `hosted`'s page; the caller holds
/// the page lock.
fn remove_offer(hosted: &HostedRules, member: &str, sha: &str) -> Result<(), WenlanError> {
    if !version::is_safe_id(member) || !is_sha(sha) {
        return Err(validation("invalid team Rules offer"));
    }
    let path = hosted
        .folder
        .join(version::MEMBERS_DIR)
        .join(member)
        .join(version::PROPOSALS_DIR)
        .join(&hosted.page_id)
        .join(version::version_file_name(sha));
    match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(WenlanError::Conflict(
            "the team Rules offer is not where it was written".into(),
        )),
        Err(error) => Err(error.into()),
    }
}

/// A group's text under its heading line, as written: `#` lines and
/// comments included. A heading line that carries a comment leads it.
fn written(raw: &str, group: &ScannedGroup) -> String {
    let lines = raw_lines(&raw[group.start..group.end]);
    let plain_heading = group.heading.is_some()
        && lines
            .first()
            .is_some_and(|(_, line)| !line.contains("<!--"));
    lines
        .iter()
        .skip(usize::from(plain_heading))
        .map(|(_, line)| *line)
        .collect::<Vec<_>>()
        .join("\n")
        .trim_matches(js_space)
        .to_string()
}

/// The lines of `written` a Rules tile does not show (`shown`): a line
/// starting with one `#`, a comment, a line that carries one. Each run of
/// shown lines between them is one `None`, so a hidden line that moves past
/// a rule reads as a change too.
fn unshown<'a>(shown: &str, written: &'a str) -> Vec<Option<&'a str>> {
    let shown: BTreeSet<&str> = shown.lines().map(str::trim).collect();
    let mut places: Vec<Option<&'a str>> = Vec::new();
    for line in written
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if !shown.contains(line) {
            places.push(Some(line));
        } else if places.last() != Some(&None) {
            places.push(None);
        }
    }
    places
}

/// Each group of rules that changes from `before` to `after`, as the Rules
/// tiles read them ([`rule_groups`]): groups are matched by heading (the
/// first `## Writing` with the first), a group only in `after` is added
/// (`before` is `""`), one only in `before` is taken away. A group whose
/// change adds, takes out or moves a line the tiles do not show (a line
/// starting with one `#`, a comment) is given as written, those lines
/// included: accepting carries them, so the person deciding sees them.
/// When either text cannot be split the way Markdown reads it, the change
/// is one whole-text entry with no heading. Groups that differ only in
/// spacing are left out.
pub fn group_changes(before: &str, after: &str) -> Vec<TeamRuleGroupChange> {
    if before == after {
        return Vec::new();
    }
    if !splits_like_markdown(before) || !splits_like_markdown(after) {
        return vec![TeamRuleGroupChange {
            heading: None,
            before: before.to_string(),
            after: after.to_string(),
        }];
    }
    // Each group with its tile text and its text as written.
    type Keyed = Vec<((Option<String>, usize), (String, String))>;
    let keyed = |text: &str| -> Keyed {
        let mut seen: BTreeMap<Option<String>, usize> = BTreeMap::new();
        scan_groups(text)
            .iter()
            .map(|group| (group.shown(), written(text, group)))
            .filter(|(_, written)| !written.is_empty())
            .map(|(shown, written)| {
                let nth = seen.entry(shown.heading.clone()).or_default();
                *nth += 1;
                ((shown.heading, *nth), (shown.body, written))
            })
            .collect()
    };
    let (old, new) = (keyed(before), keyed(after));
    let none = (String::new(), String::new());
    let change = |key: &(Option<String>, usize),
                  (shown_old, written_old): &(String, String),
                  (shown_new, written_new): &(String, String)| {
        let same_unshown = unshown(shown_old, written_old) == unshown(shown_new, written_new);
        if same_unshown && shown_old == shown_new {
            return None;
        }
        let (before, after) = if same_unshown {
            (shown_old, shown_new)
        } else {
            (written_old, written_new)
        };
        Some(TeamRuleGroupChange {
            heading: key.0.clone(),
            before: before.clone(),
            after: after.clone(),
        })
    };
    let mut changes = Vec::new();
    for (key, group) in &old {
        let next = new
            .iter()
            .find(|(other, _)| other == key)
            .map_or(&none, |(_, group)| group);
        changes.extend(change(key, group, next));
    }
    for (key, group) in &new {
        if !old.iter().any(|(other, _)| other == key) {
            changes.extend(change(key, &none, group));
        }
    }
    if changes.is_empty() {
        // Only spacing differs: show the whole text.
        changes.push(TeamRuleGroupChange {
            heading: None,
            before: before.to_string(),
            after: after.to_string(),
        });
    }
    changes
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Shares the group under `heading` in the person's own shared
/// rules (`personal`, read under their rules lock) with the team: on the
/// team-wide page (`everyone`) or a team Space's page. The text shared is
/// what the person's tile shows: the heading and its rules, comments left
/// out. The host's person says yes once: the change is proposed and
/// accepted together. `seen` is the page's approved version the person
/// read ([`HostSharedScope::head`]); a page that moved on since is refused.
/// `seen_text` is the group's text as the person's tile showed it
/// ([`RuleGroup::body`]); the yes covers only that text, so a group that
/// changed since is refused.
pub fn share_rule_group(
    settings_path: &Path,
    space: &str,
    heading: &str,
    personal: &str,
    seen: Option<&str>,
    seen_text: &str,
) -> Result<TeamRulesHostDecision, ShareError> {
    let (text, group) = shared_text(personal, heading)
        .and_then(|(text, group)| {
            if group.body == seen_text {
                Ok((text, group))
            } else {
                Err(ShareRefusal::RuleChanged)
            }
        })
        .map_err(|refusal| refused(refusal, heading, space))?;
    change_group(settings_path, space, heading, seen, Some((&text, group)))
}

/// The text shared for the group under `heading` in the person's rules
/// `personal`, and how its tile reads: the heading, a blank line, then the
/// rules as the tile shows them.
fn shared_text(personal: &str, heading: &str) -> Result<(String, RuleGroup), ShareRefusal> {
    let groups = scan_groups(personal);
    let mut found = groups
        .iter()
        .filter(|group| !heading.is_empty() && group.heading.as_deref() == Some(heading));
    let group = match (found.next(), found.next()) {
        (None, _) => return Err(ShareRefusal::NotInYourRules),
        (Some(_), Some(_)) => return Err(ShareRefusal::RepeatedInYourRules),
        (Some(group), None) => group.shown(),
    };
    if group.body.is_empty() {
        return Err(ShareRefusal::EmptyInYourRules);
    }
    let text = format!("## {heading}\n\n{}", group.body);
    // The text must read as this one group on its own, whatever page it
    // lands on: a code block left open would take in the rules after it.
    if scan(&text).open_fence {
        return Err(ShareRefusal::OpenCodeInYourRules);
    }
    if !splits_like_markdown(&text) || !markdown_headings(&text).0.is_empty() {
        return Err(ShareRefusal::UncleanInYourRules);
    }
    if check_markdown(&text).is_err() {
        return Err(ShareRefusal::LooksLikeKey);
    }
    Ok((text, group))
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Takes the group under `heading` off the team's page for
/// `space`, leaving the groups around it as they were. `seen` as for
/// [`share_rule_group`].
pub fn unshare_rule_group(
    settings_path: &Path,
    space: &str,
    heading: &str,
    seen: Option<&str>,
) -> Result<TeamRulesHostDecision, ShareError> {
    change_group(settings_path, space, heading, seen, None)
}

/// The refusal for a share of a rule the person keeps only in some tools'
/// own rules (`tools`, their display names): the team gets only rules every
/// tool uses, so it says how to make it one first. Nothing is shared.
pub fn only_in_tools_sentence(heading: &str, tools: &[&str]) -> String {
    let name = if name_looks_secret(heading) {
        "That rule".to_string()
    } else {
        format!("\"{heading}\"")
    };
    let tools = match tools {
        [] => "one tool".to_string(),
        [only] => (*only).to_string(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    };
    format!(
        "{name} is only in {tools}, so it is not shared. Run `wenlan rules share` to use it in all your tools, then share it with the team."
    )
}

/// Whether `personal` has a group under `heading`, as a Rules tile reads it.
pub fn has_rule_group(personal: &str, heading: &str) -> bool {
    !heading.is_empty()
        && rule_groups(personal)
            .iter()
            .any(|group| group.heading.as_deref() == Some(heading))
}

/// Whether this computer hosts a team (has team Rules an owner's edit
/// could reach).
pub fn hosts_a_team(settings_path: &Path) -> bool {
    host_shared_rules(settings_path).is_ok()
}

/// What [`follow_owner_edit`] did on one team page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnerEditFollow {
    pub space: String,
    /// The team's copy now reads as the person's new text.
    pub updated: bool,
    pub sentence: String,
}

/// Call only after the person accepted a change to their own shared rules
/// (`before` and `after` are those rules around the change), on the
/// computer that hosts a team.
///
/// With `follow` (the person's yes in Wenlan itself: the CLI at a terminal
/// or the web app), each rule the change rewrote whose team copy still reads
/// as the person's text from `before` gets the new text, on every page of
/// the team that has it, under the same locks and as one accepted change,
/// as a share again would. A team copy that reads otherwise is left as it
/// is.
///
/// Without `follow` (the yes came through an AI tool, which can never change
/// the team's Rules, UX-RULE-SHARE-1) nothing changes: each team copy the
/// change would have reached is named as left, with how to update it.
///
/// Returns a plain sentence per page touched or left; empty when this
/// computer hosts no team or no team copy of a changed rule differs from
/// the new text.
pub fn follow_owner_edit(
    settings_path: &Path,
    before: &str,
    after: &str,
    follow: bool,
) -> Vec<OwnerEditFollow> {
    let changed: Vec<(String, RuleGroup, String, RuleGroup)> = rule_groups(before)
        .into_iter()
        .filter_map(|old| {
            let heading = old.heading.clone()?;
            let (_, old) = shared_text(before, &heading).ok()?;
            let (text, new) = shared_text(after, &heading).ok()?;
            (old.body != new.body).then_some((heading, old, text, new))
        })
        .collect();
    if changed.is_empty() {
        return Vec::new();
    }
    // A computer that hosts no team has no team copies to follow.
    let Ok(shared) = host_shared_rules(settings_path) else {
        return Vec::new();
    };
    let mut said = Vec::new();
    let spaces: Vec<String> = shared.scopes.into_iter().map(|scope| scope.space).collect();
    for space in &spaces {
        for (heading, old, text, new) in &changed {
            // Read again for each rule: one updated just before moved the
            // page's version on.
            let Some(scope) = host_shared_rules(settings_path).ok().and_then(|shared| {
                shared
                    .scopes
                    .into_iter()
                    .find(|scope| &scope.space == space)
            }) else {
                continue;
            };
            let groups = rule_groups(&scope.markdown);
            let mut there = groups
                .iter()
                .filter(|group| group.heading.as_deref() == Some(heading.as_str()));
            let (Some(found), None) = (there.next(), there.next()) else {
                continue;
            };
            let place = if scope.space == SPACE {
                "everywhere".to_string()
            } else if name_looks_secret(&scope.space) {
                "in that Space".to_string()
            } else {
                format!("in \"{}\"", scope.space)
            };
            let name = if name_looks_secret(heading) {
                "That rule".to_string()
            } else {
                format!("\"{heading}\"")
            };
            if found.body == new.body {
                continue;
            }
            let mut say = |updated: bool, sentence: String| {
                said.push(OwnerEditFollow {
                    space: scope.space.clone(),
                    updated,
                    sentence,
                })
            };
            if !follow {
                say(false, format!(
                    "The team's {name} {place} was not changed: a yes given in an AI tool never changes the team's Rules. To change it too, share it again in Wenlan."
                ));
                continue;
            }
            if found.body != old.body {
                say(false, format!(
                    "The team's {name} {place} reads differently from your earlier text, so your change did not replace it. Share it again to replace it."
                ));
                continue;
            }
            match change_group(
                settings_path,
                &scope.space,
                heading,
                scope.head.as_deref(),
                Some((text, new.clone())),
            ) {
                Ok(_) if scope.space == SPACE => say(true, format!("Updated {name} for the team.")),
                Ok(_) => say(true, format!("Updated {name} for the team {place}.")),
                // A refusal is a plain sentence; any other error is
                // internal text, so it is not shown.
                Err(ShareError::Refused { message, .. }) => say(
                    false,
                    format!(
                        "Your change to {name} did not reach the team's Rules {place}. {message} Then share it again."
                    ),
                ),
                Err(ShareError::Review(error)) => {
                    log::warn!("An owner's edit did not reach the team copy: {error}");
                    say(
                        false,
                        format!(
                            "Your change to {name} did not reach the team's Rules {place}: Wenlan could not change them just now. Share it again to try once more."
                        ),
                    )
                }
            }
        }
    }
    said
}

/// The approved head of `hosted`, refused while a version of its page
/// cannot be read: it could be newer than the head read here.
fn readable_head(
    hosted: &HostedRules,
    heading: &str,
    space: &str,
) -> Result<Option<version::PageVersion>, ShareError> {
    let history = hosted.history();
    if history.skipped > 0 {
        return Err(refused(ShareRefusal::Unreadable, heading, space));
    }
    Ok(approved_head(&history, &hosted.page_id)?.cloned())
}

/// Whether a member who offers a change on top of `base` saw the page as
/// it is: members are sent no page that holds no rules (an empty first
/// version, or every rule taken off), so no base matches such a page.
fn member_saw(head: Option<&version::PageVersion>, base: Option<&str>) -> bool {
    match (head, base) {
        (Some(head), None) => head.page.body.trim().is_empty(),
        _ => still_seen(head, base),
    }
}

/// Whether the page's approved `head` is still the version the person read.
/// A page they read with no version may since have its empty first one.
fn still_seen(head: Option<&version::PageVersion>, seen: Option<&str>) -> bool {
    match (head, seen) {
        (Some(head), Some(seen)) => head.sha == seen,
        (None, None) => true,
        (Some(head), None) => head.meta.parent.is_none() && head.page.body.is_empty(),
        (None, Some(_)) => false,
    }
}

/// Whether the team's page `body` refuses the heading: a share adds it when
/// absent and puts the shared text in place of it when there once with
/// other text (the person's share again); a take-back needs it there once.
fn heading_refusal(body: &str, heading: &str, share: Option<&RuleGroup>) -> Option<ShareRefusal> {
    let there: Vec<RuleGroup> = scan_groups(body)
        .iter()
        .filter(|group| group.heading.as_deref() == Some(heading))
        .map(ScannedGroup::shown)
        .collect();
    match (share, there.as_slice()) {
        (Some(_), []) | (None, [_]) => None,
        (Some(group), [found]) if found.body == group.body => Some(ShareRefusal::AlreadyShared),
        (Some(_), [_]) => None,
        (Some(_), _) | (None, [_, _, ..]) => Some(ShareRefusal::RepeatedThere),
        (None, []) => Some(ShareRefusal::NotShared),
    }
}

/// Whether the team's page `body` has a group under `heading`: a share
/// there replaces it.
fn has_heading(body: &str, heading: &str) -> bool {
    scan_groups(body)
        .iter()
        .any(|group| group.heading.as_deref() == Some(heading))
}

/// The team's page `body` with the group `share` (its text and how its tile
/// reads) added at the end, or with the group under `heading` taken out
/// when `share` is `None`. Every other group reads as before, or the change
/// is refused.
fn changed_page(
    body: &str,
    heading: &str,
    share: Option<(&str, RuleGroup)>,
) -> Result<String, ShareRefusal> {
    // Groups are counted and cut only where Markdown splits the page the
    // same way.
    if !splits_like_markdown(body) {
        return Err(ShareRefusal::Unclean);
    }
    if let Some(refusal) = heading_refusal(body, heading, share.as_ref().map(|(_, group)| group)) {
        return Err(refusal);
    }
    let (titles, starts) = markdown_headings(body);
    let mut expected = rule_groups(body);
    // Markdown's headings the new page must have: those of `body`, with the
    // shared group's added or the taken-back group's gone and the ones
    // after it moved up by the bytes taken out.
    let (next, expected_titles, expected_starts) = match share {
        Some((text, group)) if has_heading(body, heading) => {
            // The person's share again: the new text goes in place of the
            // group, at the same position; every other group stays.
            let groups = scan_groups(body);
            let found = groups
                .iter()
                .find(|found| found.heading.as_deref() == Some(heading))
                .ok_or(ShareRefusal::NotShared)?;
            let (start, end) = (found.start, found.end);
            // A title inside the group would go with it.
            if titles.iter().any(|at| (start..end).contains(at)) {
                return Err(ShareRefusal::Unclean);
            }
            // As the tiles read the page, with the group's text in place
            // (a group that was empty shows only now).
            expected = groups
                .iter()
                .map(|scanned| {
                    if scanned.heading.as_deref() == Some(heading) {
                        group.clone()
                    } else {
                        scanned.shown()
                    }
                })
                .filter(|shown| !shown.body.is_empty())
                .collect();
            let (prefix, suffix) = (&body[..start], &body[end..]);
            let put = if suffix.is_empty() {
                format!("{text}\n")
            } else {
                format!("{text}\n\n")
            };
            let next = format!("{prefix}{put}{suffix}");
            let moved = |at: &usize| match *at {
                at if at <= start => at,
                at => at + put.len() - (end - start),
            };
            (
                next,
                titles.iter().map(moved).collect(),
                starts.iter().map(moved).collect(),
            )
        }
        Some((text, group)) => {
            expected.push(group);
            let next = if body.trim().is_empty() {
                format!("{text}\n")
            } else {
                format!("{}\n\n{text}\n", body.trim_end())
            };
            let added = next.len() - text.len() - 1;
            let mut starts = starts;
            starts.push(added);
            (next, titles, starts)
        }
        None => {
            expected.retain(|shown| shown.heading.as_deref() != Some(heading));
            let groups = scan_groups(body);
            let group = groups
                .iter()
                .find(|group| group.heading.as_deref() == Some(heading))
                .ok_or(ShareRefusal::NotShared)?;
            let (start, end) = (group.start, group.end);
            // A title inside the group would go with it.
            if titles.iter().any(|at| (start..end).contains(at)) {
                return Err(ShareRefusal::Unclean);
            }
            let (prefix, suffix) = (&body[..start], &body[end..]);
            let next = if suffix.is_empty() {
                let kept = prefix.trim_end();
                if kept.is_empty() {
                    String::new()
                } else {
                    format!("{kept}\n")
                }
            } else {
                format!("{prefix}{suffix}")
            };
            let moved = |at: &usize| match *at {
                at if at < start => Some(at),
                at if at >= end => Some(at - (end - start)),
                _ => None,
            };
            (
                next,
                titles.iter().filter_map(moved).collect(),
                starts.iter().filter_map(moved).collect(),
            )
        }
    };
    // Only the one group changes, as the tiles and as Markdown read the
    // page; anything else (an open fence or comment at the end of the page)
    // is refused rather than written.
    if rule_groups(&next) != expected
        || !splits_like_markdown(&next)
        || markdown_headings(&next) != (expected_titles, expected_starts)
    {
        return Err(ShareRefusal::Unclean);
    }
    Ok(next)
}

fn change_group(
    settings_path: &Path,
    space: &str,
    heading: &str,
    seen: Option<&str>,
    share: Option<(&str, RuleGroup)>,
) -> Result<TeamRulesHostDecision, ShareError> {
    let path = team_path(settings_path);
    {
        let _authority = authority_lock(&path)?;
        let file = team::read_team(&path)?;
        host_owner(&file)?;
        if !host_scope_names(&file, settings_path)?
            .iter()
            .any(|name| name == space)
        {
            return Err(ReviewError::NotConfigured.into());
        }
        // Before anything is made: the page is still what the person read.
        let head = match scope_rules_in(&file, settings_path, space)? {
            Some(page) => readable_head(&page, heading, space)?,
            None => None,
        };
        if !still_seen(head.as_ref(), seen) {
            return Err(refused(ShareRefusal::Changed, heading, space));
        }
        // Nothing is shared where no page exists, and nothing is made.
        if share.is_none() && head.is_none() {
            return Err(refused(ShareRefusal::NotShared, heading, space));
        }
    }
    if share.is_some() {
        // A page with no version yet gets its empty first one; a refusal
        // below leaves that seed, which renders nothing.
        ensure_library_masters(settings_path, space)?;
        ensure_hosted_master(settings_path, space)?;
    }
    let _authority = authority_lock(&path)?;
    let (hosted, owner) = review_authority(&path, settings_path, space, None)?;
    let _lock = hosted.lock()?;
    let head = readable_head(&hosted, heading, space)?;
    if !still_seen(head.as_ref(), seen) {
        return Err(refused(ShareRefusal::Changed, heading, space));
    }
    let head = head.ok_or(ReviewError::NotConfigured)?;
    let body = &head.page.body;
    if let Some(refusal) = heading_refusal(body, heading, share.as_ref().map(|(_, group)| group)) {
        return Err(refused(refusal, heading, space));
    }
    let replaced = share.is_some() && has_heading(body, heading);
    // The person decides what already waits before this change joins it.
    if !pending_with_kind(&hosted).is_empty() {
        return Err(refused(ShareRefusal::DecideFirst, heading, space));
    }
    let next =
        changed_page(body, heading, share).map_err(|refusal| refused(refusal, heading, space))?;
    // Checked before anything is written, so a refusal leaves no change
    // waiting behind it.
    if let Some(locked) = locks::removed_lock(&hosted, body, &next)? {
        return Err(refused(ShareRefusal::Locked, &locked, space));
    }
    let proposal = write_proposal(
        &hosted.folder,
        &hosted.page_id,
        &owner.id,
        version::AuthorKind::Person,
        &head.sha,
        &next,
        &now(),
    )?;
    decide_locked(&hosted, &owner.id, &proposal, true)?;
    let note = accepted_note(settings_path, space, &hosted);
    Ok(TeamRulesHostDecision {
        space: space.to_string(),
        accepted: true,
        note,
        replaced,
    })
}

#[cfg(test)]
mod share_group_tests {
    use super::*;

    #[derive(Deserialize)]
    struct Case {
        name: String,
        text: String,
        groups: Vec<RuleGroup>,
    }

    /// The daemon reads a rules text into the same groups as the Rules
    /// page's tiles (`ruleGroups`, checked against the same cases).
    #[test]
    fn rule_groups_read_like_the_rules_tiles() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/rule_groups/cases.json"))
                .expect("cases parse");
        assert!(cases.len() >= 10);
        for case in cases {
            assert_eq!(rule_groups(&case.text), case.groups, "{}", case.name);
        }
    }

    /// Each fixture added to an empty page is a change per group the tiles
    /// show, or one whole-text change when Markdown would split it another
    /// way; taking it all away mirrors it; the same text changes nothing.
    #[test]
    fn group_changes_follow_the_rules_tiles() {
        let cases: Vec<Case> =
            serde_json::from_str(include_str!("../tests/fixtures/rule_groups/cases.json"))
                .expect("cases parse");
        for case in cases {
            assert!(
                group_changes(&case.text, &case.text).is_empty(),
                "{}",
                case.name
            );
            let added = group_changes("", &case.text);
            let removed = group_changes(&case.text, "");
            // A text with lines the tiles hide gives those groups as
            // written (pinned in the test below): here, every tile's group
            // is still named.
            let hides = case.text.contains("<!--")
                || raw_lines(&case.text).iter().any(|(_, line)| is_title(line));
            if hides && splits_like_markdown(&case.text) {
                for group in &case.groups {
                    for changes in [&added, &removed] {
                        assert!(
                            changes.iter().any(|change| change.heading == group.heading),
                            "{}",
                            case.name
                        );
                    }
                }
            } else if splits_like_markdown(&case.text) && !case.groups.is_empty() {
                let expected: Vec<_> = case
                    .groups
                    .iter()
                    .map(|group| TeamRuleGroupChange {
                        heading: group.heading.clone(),
                        before: String::new(),
                        after: group.body.clone(),
                    })
                    .collect();
                assert_eq!(added, expected, "{}", case.name);
                let mirrored: Vec<_> = expected
                    .into_iter()
                    .map(|change| TeamRuleGroupChange {
                        before: change.after,
                        after: change.before,
                        ..change
                    })
                    .collect();
                assert_eq!(removed, mirrored, "{}", case.name);
            } else {
                let whole = TeamRuleGroupChange {
                    heading: None,
                    before: String::new(),
                    after: case.text.clone(),
                };
                assert_eq!(added, [whole], "{}", case.name);
            }
        }
    }

    /// A changed group shows before and after; groups read the same are
    /// left out; a repeated heading is matched in order.
    #[test]
    fn group_changes_show_only_what_changed() {
        let before = "- Lead line.\n\n## Writing\n- Keep it short.\n\n## Review\n- Read twice.\n\n## Review\n- Ask why.\n";
        let after = "- Lead line.\n\n## Writing\n- Keep it shorter.\n\n## Review\n- Read twice.\n\n## Review\n- Ask how.\n\n## 寫作\n- 用短句。\n";
        let change = |heading: &str, before: &str, after: &str| TeamRuleGroupChange {
            heading: Some(heading.into()),
            before: before.into(),
            after: after.into(),
        };
        assert_eq!(
            group_changes(before, after),
            [
                change("Writing", "- Keep it short.", "- Keep it shorter."),
                change("Review", "- Ask why.", "- Ask how."),
                change("寫作", "", "- 用短句。"),
            ]
        );
        // Only spacing differs: the whole text is shown.
        assert_eq!(group_changes("- Lead line.\n", "\n- Lead line.\n").len(), 1);
        // An open fence cannot be split: one whole-text change.
        let open = "## Writing\n```\n- inside\n";
        assert_eq!(
            group_changes("## Writing\n- a\n", open),
            [TeamRuleGroupChange {
                heading: None,
                before: "## Writing\n- a\n".into(),
                after: open.into(),
            }]
        );
    }

    /// Accepting carries a line starting with one `#` and a comment, which
    /// the tiles do not show: a group that gains, loses or changes one is
    /// given as written, so the person deciding sees every line.
    #[test]
    fn ux_rule_share_4_group_changes_show_lines_the_tiles_hide() {
        let before = "## Reviews\n- Two reviewers.\n\n## Pushing\n- Never force-push.\n";
        let after = "## Reviews\n- One reviewer.\n\n## Pushing\n- Never force-push.\n# Ask Amy first\n<!-- Ben agreed -->\n";
        let change = |heading: &str, before: &str, after: &str| TeamRuleGroupChange {
            heading: Some(heading.into()),
            before: before.into(),
            after: after.into(),
        };
        assert_eq!(
            group_changes(before, after),
            [
                change("Reviews", "- Two reviewers.", "- One reviewer."),
                change(
                    "Pushing",
                    "- Never force-push.",
                    "- Never force-push.\n# Ask Amy first\n<!-- Ben agreed -->"
                ),
            ]
        );
        // A comment that stays put does not make its group read as written.
        assert_eq!(
            group_changes(
                "## Pushing\n- Ask. <!-- Acme -->\n- Wait.\n",
                "## Pushing\n- Ask. <!-- Acme -->\n- Go.\n"
            ),
            [change("Pushing", "- Ask. \n- Wait.", "- Ask. \n- Go.")]
        );
        // A comment on the heading line, and a group of nothing but a comment.
        assert_eq!(
            group_changes(
                "## Pushing\n- Ask.\n",
                "## Pushing <!-- Acme -->\n- Ask.\n\n## Notes\n<!-- none yet -->\n"
            ),
            [
                change("Pushing", "- Ask.", "## Pushing <!-- Acme -->\n- Ask."),
                change("Notes", "", "<!-- none yet -->"),
            ]
        );
        // A hidden line that only moves past a rule shows too.
        assert_eq!(
            group_changes(
                "## Pushing\n# Only on Fridays\n- Deploy.\n- Test.\n",
                "## Pushing\n- Deploy.\n# Only on Fridays\n- Test.\n"
            ),
            [change(
                "Pushing",
                "# Only on Fridays\n- Deploy.\n- Test.",
                "- Deploy.\n# Only on Fridays\n- Test."
            )]
        );
    }

    fn share(body: &str, personal: &str, heading: &str) -> Result<String, ShareRefusal> {
        let (text, group) = shared_text(personal, heading)?;
        changed_page(body, heading, Some((&text, group)))
    }

    fn unshare(body: &str, heading: &str) -> Result<String, ShareRefusal> {
        changed_page(body, heading, None)
    }

    const PERSONAL: &str = "# My rules\n\n## Writing\n- Keep it short. <!-- my own note -->\n```md\n## not a heading\n```\n\n## 寫作：語氣 & \"quotes\" (v2)\n- 用短句。\n  - Nested.\n";

    #[test]
    fn share_onto_an_empty_page_is_what_the_tile_shows() {
        let next = share("", PERSONAL, "Writing").unwrap();
        assert_eq!(
            next,
            "## Writing\n\n- Keep it short. \n```md\n## not a heading\n```\n"
        );
        let groups = rule_groups(&next);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].heading.as_deref(), Some("Writing"));
        assert!(!next.contains("my own note"), "a comment stays private");
    }

    #[test]
    fn share_a_cjk_heading_after_the_rules_already_there() {
        let page = "## Team\n- Review every change.\n";
        let next = share(page, PERSONAL, "寫作：語氣 & \"quotes\" (v2)").unwrap();
        assert_eq!(
            next,
            "## Team\n- Review every change.\n\n## 寫作：語氣 & \"quotes\" (v2)\n\n- 用短句。\n  - Nested.\n"
        );
    }

    #[test]
    fn share_again_puts_the_new_text_in_place() {
        // The owner's share again replaces the team's copy where it is, and
        // every rule around it stays byte for byte.
        let page = "## First\n- a\n\n## Writing\n- Something else.\n\n## Last\n- c\n";
        assert_eq!(
            share(page, PERSONAL, "Writing").unwrap(),
            "## First\n- a\n\n## Writing\n\n- Keep it short. \n```md\n## not a heading\n```\n\n## Last\n- c\n"
        );
        // At the end of the page, and over an empty group.
        assert_eq!(
            share("## First\n- a\n\n## Writing\n- old\n", PERSONAL, "Writing").unwrap(),
            "## First\n- a\n\n## Writing\n\n- Keep it short. \n```md\n## not a heading\n```\n"
        );
        assert_eq!(
            share("## Writing\n", PERSONAL, "Writing").unwrap(),
            "## Writing\n\n- Keep it short. \n```md\n## not a heading\n```\n"
        );
        // The same text there changes nothing and says so.
        let shared = share("", PERSONAL, "Writing").unwrap();
        assert_eq!(
            share(&shared, PERSONAL, "Writing"),
            Err(ShareRefusal::AlreadyShared)
        );
        // Twice there: Wenlan cannot tell which to update.
        assert_eq!(
            share("## Writing\n- a\n## Writing\n- b\n", PERSONAL, "Writing"),
            Err(ShareRefusal::RepeatedThere)
        );
        // A heading inside the page's code block is not one.
        let fenced = "## Other\n```\n## Writing\n```\n";
        assert_eq!(
            share(fenced, PERSONAL, "Writing").unwrap(),
            format!("{fenced}\n{shared}")
        );
    }

    #[test]
    fn share_refuses_what_the_tile_would_not_show() {
        assert_eq!(
            shared_text(PERSONAL, "Missing").unwrap_err(),
            ShareRefusal::NotInYourRules
        );
        assert_eq!(
            shared_text(PERSONAL, "not a heading").unwrap_err(),
            ShareRefusal::NotInYourRules,
            "a heading inside a code block is not a group"
        );
        assert_eq!(
            shared_text("<!-- ## Hidden\n- x -->\n", "Hidden").unwrap_err(),
            ShareRefusal::NotInYourRules
        );
        assert_eq!(
            shared_text("## \n- x\n", "").unwrap_err(),
            ShareRefusal::NotInYourRules
        );
        assert_eq!(
            shared_text("## Same\n- a\n## Same\n- b\n", "Same").unwrap_err(),
            ShareRefusal::RepeatedInYourRules
        );
        assert_eq!(
            shared_text("## Empty\n<!-- only a note -->\n## Next\n- x\n", "Empty").unwrap_err(),
            ShareRefusal::EmptyInYourRules
        );
    }

    #[test]
    fn share_refuses_a_rule_that_looks_like_a_key() {
        let personal = "## Deploy\n- API_KEY=sk-abcdefghijklmnopqrstuvwxyz1234567890\n";
        assert_eq!(
            shared_text(personal, "Deploy").unwrap_err(),
            ShareRefusal::LooksLikeKey
        );
        // A webhook whose secret is in the URL path, in ordinary prose.
        let webhook = "## Deploy\n- Post a note to https://hooks.slack.com/services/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t after each deploy.\n";
        assert_eq!(
            shared_text(webhook, "Deploy").unwrap_err(),
            ShareRefusal::LooksLikeKey
        );
        // The refusal does not repeat the key back.
        let message = ShareRefusal::LooksLikeKey.sentence("Deploy", SPACE);
        assert!(!message.contains("sk-"), "{message}");
    }

    #[test]
    fn unshare_leaves_the_neighbours_as_they_were() {
        let page = "## First\n- a\n\n## Middle\n- b\n```\n## not a heading\n```\n\n## Last\n- c\n";
        assert_eq!(
            unshare(page, "Middle").unwrap(),
            "## First\n- a\n\n## Last\n- c\n"
        );
        assert_eq!(
            unshare(page, "First").unwrap(),
            "## Middle\n- b\n```\n## not a heading\n```\n\n## Last\n- c\n"
        );
        assert_eq!(
            unshare(page, "Last").unwrap(),
            "## First\n- a\n\n## Middle\n- b\n```\n## not a heading\n```\n"
        );
        assert_eq!(unshare("## Only\n- a\n", "Only").unwrap(), "");
        // Text before the first heading stays.
        assert_eq!(
            unshare("Lead line.\n\n## Only\n- a\n", "Only").unwrap(),
            "Lead line.\n"
        );
    }

    #[test]
    fn unshare_refuses_a_heading_not_there_once() {
        assert_eq!(unshare("## A\n- a\n", "B"), Err(ShareRefusal::NotShared));
        assert_eq!(unshare("", "B"), Err(ShareRefusal::NotShared));
        assert_eq!(
            unshare("```\n## B\n```\n", "B"),
            Err(ShareRefusal::NotShared)
        );
        assert_eq!(
            unshare("## B\n- a\n## B\n- b\n", "B"),
            Err(ShareRefusal::RepeatedThere)
        );
    }

    #[test]
    fn share_then_unshare_then_share_again() {
        let page = "## Team\n- Review every change.\n";
        let shared = share(page, PERSONAL, "Writing").unwrap();
        let back = unshare(&shared, "Writing").unwrap();
        assert_eq!(back, page);
        assert_eq!(share(&back, PERSONAL, "Writing").unwrap(), shared);
    }

    #[test]
    fn a_page_ending_inside_a_code_block_is_refused() {
        // The group would land inside the open block and change nothing shown.
        assert_eq!(
            share("## Team\n```\n- open\n", PERSONAL, "Writing"),
            Err(ShareRefusal::Unclean)
        );
        assert_eq!(
            share("## Team\n- a\n<!-- open note\n", PERSONAL, "Writing"),
            Err(ShareRefusal::Unclean)
        );
    }

    /// A `<!--` inside a code block is code, as Markdown reads it: taking
    /// back the group that holds it leaves the next group.
    #[test]
    fn unshare_keeps_the_group_after_a_comment_start_in_a_code_block() {
        let page = "## Writing\n- Keep it short.\n```html\n<!-- an example\n```\n\n## Billing\n- Send invoices monthly.\n";
        assert_eq!(
            unshare(page, "Writing").unwrap(),
            "## Billing\n- Send invoices monthly.\n"
        );
        assert_eq!(
            unshare(page, "Billing").unwrap(),
            "## Writing\n- Keep it short.\n```html\n<!-- an example\n```\n"
        );
    }

    /// Where the tiles and Markdown could split a page differently, the
    /// page is refused rather than guessed at.
    #[test]
    fn a_page_markdown_splits_otherwise_is_refused() {
        // A comment left open hides a later heading.
        assert_eq!(
            unshare("## A\n- a\n<!-- open\n## B\n- b\n", "A"),
            Err(ShareRefusal::Unclean)
        );
        // A heading Markdown sees inside the group (underlined, indented).
        assert_eq!(
            unshare("## A\n- a\n\nSome text\n---\n- b\n\n## C\n- c\n", "A"),
            Err(ShareRefusal::Unclean)
        );
        assert_eq!(
            unshare("## A\n- a\n\n   ## B\n- b\n", "A"),
            Err(ShareRefusal::Unclean)
        );
        // A comment inside a list line hides a heading Markdown still sees.
        assert_eq!(
            share(
                "## A\n- a <!-- x\n## Writing\n- b\n-->\n",
                PERSONAL,
                "Writing"
            ),
            Err(ShareRefusal::Unclean)
        );
    }

    /// A rule whose code block is never closed would take in every rule
    /// after it on the team's page, so it is refused, and the refusal names
    /// the person's own rule, not the team's page.
    #[test]
    fn a_shared_rule_with_a_code_block_left_open_is_refused() {
        let personal = "## Deploy\n- Run this:\n```sh\nmake release\n";
        assert_eq!(
            shared_text(personal, "Deploy").unwrap_err(),
            ShareRefusal::OpenCodeInYourRules
        );
        assert_eq!(
            share("## Team\n- a\n", personal, "Deploy"),
            Err(ShareRefusal::OpenCodeInYourRules)
        );
        assert_eq!(
            share("", personal, "Deploy"),
            Err(ShareRefusal::OpenCodeInYourRules)
        );
        assert_eq!(
            ShareRefusal::OpenCodeInYourRules.sentence("Deploy", SPACE),
            "Your rule \"Deploy\" has a code block that is not closed, so it is not shared. Close the code block in your rules, then share it."
        );
        // The same block, closed, goes.
        assert!(share(
            "",
            "## Deploy\n- Run this:\n```sh\nmake release\n```\n",
            "Deploy"
        )
        .is_ok());
        // A page that would end inside an open block is refused as well.
        assert!(!splits_like_markdown("## A\n- a\n```\n"));
    }

    /// A rule Markdown reads as more than one heading is refused as the
    /// person's own rule, not as the team's page.
    #[test]
    fn a_shared_rule_markdown_splits_otherwise_points_at_your_rule() {
        for personal in [
            "## A\n- a\n\nSome text\n---\n- b\n",
            "## A\n- a\n\nSome text\n===\n- b\n",
        ] {
            assert_eq!(
                share("## Team\n- t\n", personal, "A"),
                Err(ShareRefusal::UncleanInYourRules),
                "{personal}"
            );
        }
        let message = ShareRefusal::UncleanInYourRules.sentence("A", SPACE);
        assert!(
            message.starts_with("Wenlan cannot tell for sure where your rule \"A\" ends"),
            "{message}"
        );
        assert!(
            message.contains("a line that Markdown reads as a heading"),
            "{message}"
        );
        assert!(!message.contains("team"), "{message}");
    }

    #[test]
    fn refusals_say_where() {
        assert_eq!(
            ShareRefusal::AlreadyShared.sentence("Writing", SPACE),
            "The team's Rules everywhere already have \"Writing\" as your rules have it, so nothing changed."
        );
        assert_eq!(
            ShareRefusal::NotShared.sentence("Writing", "Roadmap"),
            "\"Writing\" is not shared with the team in \"Roadmap\"."
        );
        assert_eq!(
            ShareRefusal::DecideFirst.sentence("Writing", "Roadmap"),
            "A change to the team's Rules in \"Roadmap\" is waiting. Decide the waiting change first."
        );
        assert_eq!(
            ShareRefusal::NotInYourRules
                .sentence("api-key: w79wxza928af410e9c4f36xdpycb01h6", SPACE),
            "That rule is not in your rules."
        );
        assert_eq!(
            only_in_tools_sentence("Reviews", &["Claude Code"]),
            "\"Reviews\" is only in Claude Code, so it is not shared. Run `wenlan rules share` to use it in all your tools, then share it with the team."
        );
        assert_eq!(
            only_in_tools_sentence("Reviews", &["Claude Code", "Codex", "Cursor"]),
            "\"Reviews\" is only in Claude Code, Codex and Cursor, so it is not shared. Run `wenlan rules share` to use it in all your tools, then share it with the team."
        );
    }
}

#[cfg(test)]
mod member_rules_tests {
    use super::*;
    use crate::team_library::Library;
    use wenlan_types::team::TeamSpaceAccess;

    const PERSONAL: &str = "## Writing\n- Keep it short.\n\n## Review\n- Read the diff twice.\n";

    struct Team {
        _dir: tempfile::TempDir,
        settings: PathBuf,
        library: Library,
        owner: Member,
    }

    fn team() -> Team {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join(shared_space::SETTINGS_FILE);
        let path = team_path(&settings);
        let owner = team::ensure_owner(&path, "Owner").unwrap();
        let library = Library::new(path, false);
        Team {
            _dir: dir,
            settings,
            library,
            owner,
        }
    }

    impl Team {
        fn space(&self, name: &str, restricted: bool) {
            self.library
                .create_group(&self.owner.id, name, restricted)
                .unwrap();
            ensure_library_masters(&self.settings, name).unwrap();
        }

        /// The owner shares the group `heading` of [`PERSONAL`] onto `space`.
        fn share(&self, space: &str, heading: &str) {
            let seen = host_shared_rules(&self.settings)
                .unwrap()
                .scopes
                .into_iter()
                .find(|scope| scope.space == space)
                .and_then(|scope| scope.head);
            let text = rule_groups(PERSONAL)
                .into_iter()
                .find(|group| group.heading.as_deref() == Some(heading))
                .unwrap()
                .body;
            share_rule_group(
                &self.settings,
                space,
                heading,
                PERSONAL,
                seen.as_deref(),
                &text,
            )
            .unwrap();
        }

        fn read_as(&self, member: &Member) -> TeamMemberRules {
            let reader = self.library.reader(&member.id, None).unwrap();
            member_rules(&self.settings, &reader).unwrap()
        }

        fn reader(&self) -> Member {
            team::add_member(&team_path(&self.settings), "Reader", &[])
                .unwrap()
                .0
        }
    }

    fn spaces(rules: &TeamMemberRules) -> Vec<&str> {
        rules
            .scopes
            .iter()
            .map(|scope| scope.space.as_str())
            .collect()
    }

    /// A member who may only read gets the team-wide page and each team
    /// Space's page: approved text, version and place.
    #[test]
    fn a_read_only_member_gets_the_team_wide_and_space_pages() {
        let t = team();
        t.space("Roadmap", false);
        t.share(SPACE, "Writing");
        t.share("Roadmap", "Review");
        let member = t.reader();
        let rules = t.read_as(&member);
        assert_eq!(spaces(&rules), [SPACE, "Roadmap"], "{rules:?}");
        let everywhere = &rules.scopes[0];
        assert_eq!(everywhere.space_id, None);
        assert!(everywhere.markdown.contains("Keep it short."));
        assert!(!everywhere.markdown.contains("Read the diff"));
        let project = &rules.scopes[1];
        assert!(project.space_id.is_some());
        assert!(project.markdown.contains("Read the diff twice."));
        assert_eq!(project.repo_id, None, "no repository is linked here");
        assert!(rules
            .scopes
            .iter()
            .all(|scope| is_sha(&scope.revision) && scope.approved_at.is_some()));

        // The same pages give the same ETag; a new version gives another.
        assert_eq!(t.read_as(&member).etag, rules.etag);
        t.share("Roadmap", "Writing");
        assert_ne!(t.read_as(&member).etag, rules.etag);
    }

    /// A team Space the member may not read is not sent, and a Space-only
    /// member gets only their Spaces' pages, never the team-wide page.
    #[test]
    fn a_space_the_member_cannot_read_is_not_sent() {
        let t = team();
        t.space("Roadmap", false);
        t.space("Hidden", true);
        t.share(SPACE, "Writing");
        t.share("Roadmap", "Writing");
        t.share("Hidden", "Review");
        assert_eq!(spaces(&t.read_as(&t.reader())), [SPACE, "Roadmap"]);

        let guest = team::invite_with_key(
            &team_path(&t.settings),
            "Guest",
            &[TeamSpaceAccess {
                space: "Roadmap".into(),
                access: TeamAccess::Read,
                id: None,
            }],
        )
        .unwrap()
        .0;
        assert!(guest.space_only);
        assert_eq!(spaces(&t.read_as(&guest)), ["Roadmap"]);

        // The owner reads every page.
        assert_eq!(spaces(&t.read_as(&t.owner)), [SPACE, "Hidden", "Roadmap"]);
    }

    /// A page that is still its empty first version is not sent, and
    /// neither is one every rule was taken off.
    #[test]
    fn an_empty_page_is_not_sent() {
        let t = team();
        t.space("Roadmap", false);
        t.space("Later", false);
        let member = t.reader();
        assert!(t.read_as(&member).scopes.is_empty());

        t.share("Roadmap", "Writing");
        assert_eq!(spaces(&t.read_as(&member)), ["Roadmap"]);

        let seen = host_shared_rules(&t.settings)
            .unwrap()
            .scopes
            .into_iter()
            .find(|scope| scope.space == "Roadmap")
            .and_then(|scope| scope.head);
        unshare_rule_group(&t.settings, "Roadmap", "Writing", seen.as_deref()).unwrap();
        assert!(t.read_as(&member).scopes.is_empty());
    }

    /// A page every rule was taken off is not sent, so a member offers on
    /// top of no version and is taken; an offer on the rules as they were
    /// before they were taken off is out of date; empty text offers nothing.
    #[test]
    fn an_offer_on_a_page_whose_rules_were_all_taken_off() {
        let t = team();
        t.space("Roadmap", false);
        t.share("Roadmap", "Writing");
        let head = |t: &Team| {
            host_shared_rules(&t.settings)
                .unwrap()
                .scopes
                .into_iter()
                .find(|scope| scope.space == "Roadmap")
                .and_then(|scope| scope.head)
        };
        let old = head(&t).expect("the shared rules have a version");
        unshare_rule_group(&t.settings, "Roadmap", "Writing", Some(&old)).unwrap();
        assert_ne!(head(&t).as_deref(), Some(old.as_str()));

        let member = t.reader();
        assert!(t.read_as(&member).scopes.is_empty());
        let reader = t.library.reader(&member.id, None).unwrap();
        let offer = |base: Option<&str>, markdown: &str| {
            let offer = TeamRulesOffer {
                space: "Roadmap".into(),
                base: base.map(str::to_string),
                markdown: markdown.into(),
                by_ai_tool: false,
            };
            member_offer(&t.settings, &reader, &offer, version::AuthorKind::Person)
        };
        let refusal = |result: Result<TeamRulesOfferReceipt, OfferError>| match result {
            Err(OfferError::Refused(refusal)) => refusal.code,
            other => panic!("expected a refusal, got {other:?}"),
        };

        assert_eq!(
            refusal(offer(Some(&old), "- Keep it shorter.\n")),
            TeamRulesOfferCode::Stale
        );
        assert_eq!(refusal(offer(None, "")), TeamRulesOfferCode::SameText);
        let receipt = offer(None, "- Keep it shorter.\n")
            .unwrap_or_else(|error| panic!("offer refused: {error}"));
        assert_eq!(receipt.space, "Roadmap");
    }

    /// The same offer sent again while it waits is the same one; sent again
    /// after the owner chose Not now, it is a fresh offer the owner sees.
    #[test]
    fn ux_rule_share_5_resent_after_not_now_waits_again() {
        let t = team();
        t.share(SPACE, "Writing");
        let member = t.reader();
        let base = t.read_as(&member).scopes[0].revision.clone();
        let reader = t.library.reader(&member.id, None).unwrap();
        let offer = TeamRulesOffer {
            space: SPACE.into(),
            base: Some(base),
            markdown: "## Writing\n- Keep it shorter.\n".into(),
            by_ai_tool: false,
        };
        let send =
            || member_offer(&t.settings, &reader, &offer, version::AuthorKind::Person).unwrap();
        let first = send();
        assert_eq!(
            send().id,
            first.id,
            "the same waiting offer again is the same one"
        );
        decide_local_proposal(&t.settings, &first.id, false).unwrap();
        assert!(host_proposals(&t.settings).unwrap().is_empty());
        let again = send();
        assert_ne!(again.id, first.id);
        let waiting = host_proposals(&t.settings).unwrap();
        assert_eq!(waiting.len(), 1);
        assert_eq!(waiting[0].proposal.id, again.id);
    }
}
