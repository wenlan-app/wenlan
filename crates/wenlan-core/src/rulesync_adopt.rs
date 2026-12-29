// SPDX-License-Identifier: Apache-2.0
//! Discover the existing tool files before rulesync renders the adoption plan.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use cap_fs_ext::{DirExt, FollowSymlinks, OpenOptionsFollowExt};
use cap_std::fs::{Dir, Metadata, OpenOptions};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wenlan_types::rulesync::{RulesSetupCode as Code, RulesSetupNotice, SkillUpstream};

use crate::rulesync_personal::credentials::{
    contains_credential_bytes, credential_line_numbers, scanned_lines, CREDENTIAL_FILE_REASON,
};
use crate::rulesync_personal::cursor_rule_body;
use crate::rulesync_personal_files::{
    directory_entry_identity, location_of, require_ascii_entry_name,
    require_plain_personal_directory, PersonalFileLocation, LOCATIONS, MAX_FILE_BYTES,
    NON_ASCII_PERSONAL_NAME,
};
use crate::skill_locations::AGENT_SKILLS_DIR;

#[path = "rulesync_pointed_files.rs"]
mod pointed_files;
pub(crate) use pointed_files::sentences;
pub use pointed_files::{dead_pointers, DeadPointer};
#[path = "rulesync_skill_origin.rs"]
mod skill_origin;
pub(crate) use skill_origin::checkout_update;
pub(crate) use skill_origin::git_repository_name;

const CODEX_MANAGED_HEADER: &str =
    "<!-- Managed by Wenlan. Use wenlan rules status --sync to collect local edits. -->";
const MAX_RULE_BYTES: u64 = 1024 * 1024;
/// Resolver bytes shipped before the shell variable was renamed. Only an owned
/// bundle's resolver at this relative path may bypass the key text detector.
pub fn shipped_bundle_resolver(path: &Path, bytes: &[u8], marker: Option<&[u8]>) -> bool {
    if path != Path::new("scripts/resolve-space.sh") {
        return false;
    }
    let Some(marker) = marker.and_then(|m| std::str::from_utf8(m).ok()) else {
        return false;
    };
    let marker = marker.trim();
    if marker.len() != 16 || !marker.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false;
    }
    let hash = format!("{:x}", Sha256::digest(bytes));
    // The one resolver the Agent Skills bundle shipped (6beac4512 onward).
    hash == "2623eb7376e23f050d3570fbbae04195a4be5fe02bdb3e5ceff689d80ba87acb"
}
const MAX_CLAUDE_IMPORTS: usize = 256;
pub const MAX_ADOPTED_SKILL_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_ADOPTED_SKILL_ENTRIES: usize = 2048;
pub const MAX_ADOPTED_SKILL_DEPTH: usize = 16;

/// A skill bundle excludes local tool state, version control, and caches.
/// Its portable assets, including `agents/openai.yaml`, are still included.
pub fn skip_skill_asset(name: &str) -> bool {
    matches!(
        name,
        ".claude" | ".codex" | ".git" | ".DS_Store" | "node_modules" | "__pycache__"
    )
}

/// A tool's paths relative to the supplied home. More than one descriptor can
/// name the same tool if it has an additional skill location to discover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdoptionTarget {
    pub tool: String,
    pub rules_path: Option<PathBuf>,
    pub skills_path: Option<PathBuf>,
}

/// Keep the legacy reason in the approval fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct AdoptionSkip {
    pub reason: String,
    #[serde(skip)]
    pub code: Code,
}

impl AdoptionSkip {
    pub(crate) fn new(code: Code, reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
            code,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialLocations {
    pub rules: BTreeMap<PathBuf, RuleCredentialLocation>,
    /// Path and tool, or no tool for an unassigned shared skill.
    pub skills: BTreeMap<PathBuf, Option<String>>,
}

impl CredentialLocations {
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty() && self.skills.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleCredentialLocation {
    pub tool: Option<String>,
    /// One-based positions in the file as read.
    pub lines: Vec<usize>,
}

fn record_rule_credentials(
    locations: &mut BTreeMap<PathBuf, RuleCredentialLocation>,
    path: &Path,
    tool: Option<&str>,
    text: &str,
) -> bool {
    let lines = credential_line_numbers(text);
    if lines.is_empty() {
        return false;
    }
    locations
        .entry(path.to_owned())
        .or_insert_with(|| RuleCredentialLocation {
            tool: tool.map(str::to_owned),
            lines,
        });
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Adoption {
    pub shared: String,
    pub overlays: BTreeMap<String, String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_imported_rules: Option<BTreeSet<String>>,
    pub codex_sync_replaced: bool,
    pub skills: Vec<AdoptedSkill>,
    /// Paths relative to the adopted home, including resolved link targets.
    pub sources: BTreeSet<PathBuf>,
    pub imported_rule_paths: BTreeSet<PathBuf>,
    /// The files each tool's rules file loads, also through another file.
    pub loaded_by_tool: BTreeMap<String, BTreeSet<PathBuf>>,
    pub files: BTreeMap<PathBuf, AdoptionFile>,
    pub links: BTreeMap<PathBuf, AdoptionLink>,
    pub skill_locations: BTreeMap<PathBuf, Option<SkillUpstream>>,
    pub skill_byte_copies: BTreeMap<PathBuf, String>,
    pub personal_files: BTreeMap<PathBuf, Vec<u8>>,
    pub personal_file_notes: BTreeMap<PathBuf, String>,
    pub skipped_personal_files: BTreeMap<PathBuf, AdoptionSkip>,
    pub includes_personal_files: bool,
    pub settings: crate::rulesync_settings::personal::Adoption,
    /// Existing skill locations that will stay in place outside delivery.
    pub skipped: BTreeMap<PathBuf, AdoptionSkip>,
    /// Rule sources that stay in place outside delivery.
    pub skipped_rules: BTreeMap<PathBuf, AdoptionSkip>,
    /// Pointed files not brought in; the line pointing to each stays as written.
    pub skipped_pointers: BTreeMap<PathBuf, AdoptionSkip>,
    /// Pointed files brought in as read-when-needed items, by item name.
    pub read_when_needed: BTreeMap<String, crate::rulesync_personal::ReadWhenNeeded>,
    pub credentials: CredentialLocations,
    pub skipped_tools: Vec<String>,
    #[serde(skip)]
    pub skipped_tool_codes: Vec<RulesSetupNotice>,
    pub added_tools: Vec<String>,
    pub worktree_writes: BTreeMap<PathBuf, PathBuf>,
    pub worktree_notes: Vec<String>,
    #[serde(skip)]
    pub worktree_note_codes: Vec<RulesSetupNotice>,
    #[serde(skip)]
    pub personal_file_codes: BTreeMap<PathBuf, Code>,
    /// The files each rule line was read from, by the trimmed line: the
    /// tool's id for a tool's own rules file, the file's name for another file
    /// one of them imports.
    #[serde(skip)]
    pub rule_line_files: BTreeMap<String, BTreeSet<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdoptedSkill<Content = Vec<u8>> {
    pub name: String,
    pub shared: bool,
    pub targets: BTreeSet<String>,
    /// The skill folder, relative to home, under which each tool uses this copy.
    pub locations: BTreeMap<String, BTreeSet<PathBuf>>,
    /// Paths relative to the skill folder.
    pub files: BTreeMap<PathBuf, Content>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<SkillUpstream>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum AdoptionEntry {
    Missing,
    File(Vec<u8>),
    Symlink {
        target: PathBuf,
        /// File content observed through the link, or None for a directory link.
        bytes: Option<Vec<u8>>,
    },
    Directory,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdoptionFile {
    pub before: AdoptionEntry,
    pub after: AdoptionEntry,
}

/// Resolved content and permissions approved for a link to be detached.
/// The tool file applier separately records the raw link for exact restore.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct AdoptionLink {
    resolved: ResolvedLink,
    // Used for apply order. Personal file approvals also bind the exact
    // native link target and the resolved destination.
    #[serde(skip)]
    symlink_hops: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
enum ResolvedLink {
    Rule(ResolvedFile),
    PersonalFile {
        file: ResolvedFile,
        target: String,
        resolved_path: PathBuf,
    },
    Skill {
        mode: u32,
        directories: BTreeMap<PathBuf, u32>,
        files: BTreeMap<PathBuf, ResolvedFile>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct ResolvedFile {
    digest: [u8; 32],
    mode: u32,
}

impl ResolvedFile {
    fn new(bytes: &[u8], mode: u32) -> Self {
        Self {
            digest: Sha256::digest(bytes).into(),
            mode,
        }
    }
}

impl AdoptionLink {
    fn rule(bytes: &[u8], mode: u32, symlink_hops: usize) -> Self {
        Self {
            resolved: ResolvedLink::Rule(ResolvedFile::new(bytes, mode)),
            symlink_hops,
        }
    }

    pub fn symlink_hops(&self) -> usize {
        self.symlink_hops
    }

    pub fn file_mode(&self, relative: &Path) -> Option<u32> {
        match &self.resolved {
            ResolvedLink::Rule(file) | ResolvedLink::PersonalFile { file, .. } => {
                relative.as_os_str().is_empty().then_some(file.mode)
            }
            ResolvedLink::Skill { files, .. } => files.get(relative).map(|file| file.mode),
        }
    }

    pub fn directory_mode(&self, relative: &Path) -> Option<u32> {
        match &self.resolved {
            ResolvedLink::Skill {
                mode, directories, ..
            } => {
                if relative.as_os_str().is_empty() {
                    Some(*mode)
                } else {
                    directories.get(relative).copied()
                }
            }
            ResolvedLink::Rule(_) | ResolvedLink::PersonalFile { .. } => None,
        }
    }

    pub fn matches(&self, home: &Path, path: &Path) -> Result<bool> {
        let home = Home::open(home)?;
        let current = match &self.resolved {
            ResolvedLink::Rule(_) => {
                let mut sources = BTreeSet::new();
                let Some(file) = load_text(&home, path, &mut sources, false)?
                    .filter(|file| file.node.link.is_some())
                else {
                    return Ok(false);
                };
                if contains_credential_bytes(file.text.as_bytes()) {
                    return Ok(false);
                }
                Self::rule(file.text.as_bytes(), file.mode, file.node.symlink_hops)
            }
            ResolvedLink::PersonalFile { .. } => {
                let Some(file) = load_personal_file(&home, path, false)? else {
                    return Ok(false);
                };
                let Some(target) = &file.node.link else {
                    return Ok(false);
                };
                file.personal_link(target)?
            }
            ResolvedLink::Skill { .. } => {
                let Some(node) = home
                    .resolve(path)?
                    .filter(|node| node.link.is_some() && node.metadata.is_dir())
                else {
                    return Ok(false);
                };
                let tree = SkillTree::read(&home, &node, "", false)?;
                if tree.nested_link || !tree.credential_files.is_empty() {
                    return Ok(false);
                }
                tree.link(&node)
            }
        };
        Ok(current.resolved == self.resolved)
    }
}

/// Discover rules, source references, and current skill subsets without writing
/// to the home, data root, or a renderer's staging folder.
pub fn discover(home: &Path, targets: &[AdoptionTarget]) -> Result<Adoption> {
    discover_with_platform(home, targets, None, cfg!(windows))
}

/// `not_the_persons`: skill folders Wenlan placed for someone else (a team's
/// shared skills); never found as the person's own.
pub(super) fn discover_with_shared(
    home: &Path,
    targets: &[AdoptionTarget],
    shared: &str,
    imported_rule_paths: &BTreeSet<PathBuf>,
    not_the_persons: &BTreeSet<PathBuf>,
) -> Result<Adoption> {
    discover_using(
        home,
        targets,
        Some((shared, imported_rule_paths)),
        cfg!(windows),
        without_shared,
        not_the_persons,
    )
}

fn shared_rule_lines(text: &str) -> (String, Vec<usize>) {
    let mut safe = String::new();
    let mut credentials = Vec::new();
    for (number, line, has_key) in scanned_lines(text) {
        if has_key {
            credentials.push(number);
        } else {
            safe.push_str(line);
        }
    }
    (safe, credentials)
}

/// Discovery for a tool that kept its own version of its rule file and
/// takes the shared rules again: its own lines are found with
/// [`without_shared_kept`].
pub(super) fn discover_kept_with_shared(
    home: &Path,
    targets: &[AdoptionTarget],
    shared: &str,
    imported_rule_paths: &BTreeSet<PathBuf>,
) -> Result<Adoption> {
    discover_using(
        home,
        targets,
        Some((shared, imported_rule_paths)),
        cfg!(windows),
        without_shared_kept,
        &BTreeSet::new(),
    )
}

fn discover_with_platform(
    home: &Path,
    targets: &[AdoptionTarget],
    saved_rules: Option<(&str, &BTreeSet<PathBuf>)>,
    is_windows: bool,
) -> Result<Adoption> {
    discover_using(
        home,
        targets,
        saved_rules,
        is_windows,
        without_shared,
        &BTreeSet::new(),
    )
}

fn discover_using(
    home: &Path,
    targets: &[AdoptionTarget],
    saved_rules: Option<(&str, &BTreeSet<PathBuf>)>,
    is_windows: bool,
    own_lines: fn(&str, &str) -> String,
    not_the_persons: &BTreeSet<PathBuf>,
) -> Result<Adoption> {
    for target in targets {
        for path in [&target.rules_path, &target.skills_path]
            .into_iter()
            .flatten()
        {
            ensure!(
                normal_relative(path),
                "invalid adoption path {}",
                path.display()
            );
        }
    }
    let home = Home::open(home)?;
    let mut sources = BTreeSet::new();
    let mut credentials = CredentialLocations::default();
    let (
        shared,
        overlays,
        mut files,
        mut links,
        codex_sync_replaced,
        skipped_rules,
        claude_imported_rules,
        imported_rule_paths,
        loaded_by_tool,
        read_when_needed,
        skipped_pointers,
        rule_line_files,
    ) = discover_rules(
        &home,
        targets,
        saved_rules,
        &mut sources,
        is_windows,
        &mut credentials.rules,
        own_lines,
    )?;
    let mut skills = SkillDiscovery::new(
        &home,
        &mut sources,
        &mut files,
        &mut links,
        is_windows,
        saved_rules.map_or(&imported_rule_paths, |(_, paths)| paths),
    );
    skills.not_the_persons = not_the_persons;
    let shared_skills = Path::new(AGENT_SKILLS_DIR);
    let shared_tool = targets
        .iter()
        .find(|target| target.skills_path.as_deref() == Some(shared_skills));
    skills.scan(
        shared_skills,
        shared_tool.map(|target| target.tool.as_str()),
    )?;
    for target in targets {
        if let Some(dir) = target
            .skills_path
            .as_deref()
            .filter(|dir| *dir != shared_skills)
        {
            skills.scan(dir, Some(&target.tool))?;
        }
    }
    let skill_locations = std::mem::take(&mut skills.locations);
    credentials.skills = std::mem::take(&mut skills.credentials);
    let (skills, skipped) = skills.finish();
    Ok(Adoption {
        shared,
        overlays,
        claude_imported_rules,
        codex_sync_replaced,
        skills,
        sources,
        imported_rule_paths,
        loaded_by_tool,
        files,
        links,
        skill_locations,
        skill_byte_copies: BTreeMap::new(),
        personal_files: BTreeMap::new(),
        personal_file_notes: BTreeMap::new(),
        personal_file_codes: Default::default(),
        skipped_personal_files: BTreeMap::new(),
        includes_personal_files: false,
        settings: Default::default(),
        skipped,
        skipped_rules,
        read_when_needed,
        skipped_pointers,
        credentials,
        skipped_tools: Vec::new(),
        skipped_tool_codes: Default::default(),
        added_tools: Vec::new(),
        worktree_writes: BTreeMap::new(),
        worktree_notes: Vec::new(),
        worktree_note_codes: Default::default(),
        rule_line_files,
    })
}

fn normal_relative(path: &Path) -> bool {
    !path.as_os_str().is_empty()
        && path.to_str().is_some()
        && path
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

struct Home {
    dir: Dir,
    supplied: PathBuf,
    canonical: PathBuf,
}

struct Node {
    path: PathBuf,
    metadata: Metadata,
    link: Option<PathBuf>,
    symlink_hops: usize,
}

impl Home {
    fn open(path: &Path) -> Result<Self> {
        let supplied = std::path::absolute(path)?;
        let canonical = supplied.canonicalize().context("resolve adoption home")?;
        let dir = Dir::open_ambient_dir(&canonical, cap_std::ambient_authority())
            .context("open adoption home")?;
        Ok(Self {
            dir,
            supplied,
            canonical,
        })
    }

    fn relative_target<'a>(&self, path: &'a Path) -> Result<&'a Path> {
        if path.is_absolute() {
            return path
                .strip_prefix(&self.canonical)
                .or_else(|_| path.strip_prefix(&self.supplied))
                .with_context(|| format!("{} is outside the adoption home", path.display()));
        }
        Ok(path)
    }

    /// Resolve absolute imports and symlinks only when their absolute prefix
    /// is this home. Relative traversal may cross skill folders inside it.
    /// All metadata and byte reads use the same filesystem capability.
    fn resolve(&self, path: &Path) -> Result<Option<Node>> {
        self.resolve_checked(path, |_, _| Ok(()))
    }

    fn resolve_checked(
        &self,
        path: &Path,
        mut check: impl FnMut(&Path, bool) -> Result<()>,
    ) -> Result<Option<Node>> {
        let mut remaining = components(self.relative_target(path)?)?;
        let mut resolved = PathBuf::new();
        let mut link = None;
        let mut link_count = 0;
        while let Some(part) = remaining.pop_front() {
            if part == ".." {
                ensure!(
                    resolved.pop(),
                    "{} leaves the adoption home",
                    path.display()
                );
                continue;
            }
            let candidate = resolved.join(&part);
            check(&candidate, remaining.is_empty())?;
            let Some(metadata) = optional(self.dir.symlink_metadata(&candidate))
                .with_context(|| format!("inspect {}", candidate.display()))?
            else {
                ensure!(link_count == 0, "broken symlink at {}", path.display());
                return Ok(None);
            };
            if metadata.is_symlink() {
                link_count += 1;
                ensure!(link_count <= 40, "symlink cycle at {}", path.display());
                let target = self
                    .dir
                    .read_link_contents(&candidate)
                    .with_context(|| format!("read symlink {}", candidate.display()))?;
                ensure!(
                    target.to_str().is_some(),
                    "{} has a non-UTF-8 symlink target",
                    candidate.display()
                );
                if remaining.is_empty() && link.is_none() {
                    link = Some(target.clone());
                }
                if target.is_absolute() {
                    resolved.clear();
                }
                let mut target_components = components(self.relative_target(&target)?)?;
                target_components.append(&mut remaining);
                remaining = target_components;
            } else {
                if remaining.is_empty() {
                    return Ok(Some(Node {
                        path: candidate,
                        metadata,
                        link,
                        symlink_hops: link_count,
                    }));
                }
                ensure!(metadata.is_dir(), "{} is not a folder", candidate.display());
                resolved = candidate;
            }
        }
        let relative = if resolved.as_os_str().is_empty() {
            Path::new(".")
        } else {
            &resolved
        };
        let metadata = self.dir.symlink_metadata(relative)?;
        Ok(Some(Node {
            path: resolved,
            metadata,
            link,
            symlink_hops: link_count,
        }))
    }

    fn names(&self, node: &Node) -> Result<Vec<OsString>> {
        ensure!(
            node.metadata.is_dir(),
            "{} is not a folder",
            node.path.display()
        );
        let root = self.dir.open_dir_nofollow(&node.path)?;
        let mut names = root
            .entries()?
            .map(|entry| entry.map(|entry| entry.file_name()))
            .collect::<std::io::Result<Vec<_>>>()?;
        names.sort();
        Ok(names)
    }

    #[cfg(windows)]
    fn windows_tool_directory(&self, path: &Path) -> std::io::Result<Option<Dir>> {
        use crate::rulesync_personal::open_windows_tool_dir;

        let mut dir = self.dir.try_clone()?;
        for part in path {
            match open_windows_tool_dir(&dir, Path::new(part)) {
                Ok(child) => dir = child,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        Ok(Some(dir))
    }

    fn check_personal_directories(&self, path: &Path) -> Result<()> {
        let mut parent = self.dir.try_clone()?;
        let mut ancestor = PathBuf::new();
        for part in path {
            ancestor.push(part);
            let directory = parent.open_dir_nofollow(part)?;
            require_ascii_entry_name(&parent, part, &directory.dir_metadata()?)?;
            require_plain_personal_directory(&directory)
                .with_context(|| format!("could not preserve the ACL of {}", ancestor.display()))?;
            parent = directory;
        }
        Ok(())
    }

    fn bytes(&self, node: &Node, limit: u64, limit_label: &str) -> Result<Vec<u8>> {
        self.read_file(node, limit, limit_label, false)
            .map(|(bytes, _)| bytes)
    }

    fn read_file(
        &self,
        node: &Node,
        limit: u64,
        limit_label: &str,
        check_destination_access: bool,
    ) -> Result<(Vec<u8>, u32)> {
        self.read_file_checked(
            node,
            limit,
            limit_label,
            check_destination_access,
            |_, _| Ok(()),
        )
    }

    fn read_file_checked(
        &self,
        node: &Node,
        limit: u64,
        limit_label: &str,
        check_destination_access: bool,
        check: impl FnOnce(&cap_std::fs::File, &Metadata) -> Result<()>,
    ) -> Result<(Vec<u8>, u32)> {
        ensure!(
            node.metadata.is_file(),
            "{} is not a regular file",
            node.path.display()
        );
        ensure!(
            node.metadata.len() <= limit,
            "{} exceeds {limit_label}",
            node.path.display()
        );
        let mut options = OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt as _;
            options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
        }
        let file = self.dir.open_with(&node.path, &options);
        #[cfg(windows)]
        let file = if check_destination_access {
            file.map_err(crate::rulesync_personal::windows_access_error)
        } else {
            file
        };
        let file = file.with_context(|| format!("open {}", node.path.display()))?;
        let metadata = file.metadata()?;
        ensure!(
            metadata.is_file(),
            "{} changed while reading",
            node.path.display()
        );
        #[cfg(windows)]
        if check_destination_access {
            crate::rulesync_personal::check_windows_replacement(&file)
                .with_context(|| format!("check permissions on {}", node.path.display()))?;
        }
        #[cfg(not(windows))]
        let _ = check_destination_access;
        check(&file, &metadata)?;
        let mut bytes = Vec::new();
        (&file).take(limit + 1).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 <= limit,
            "{} exceeds {limit_label}",
            node.path.display()
        );
        Ok((bytes, permission_mode(&file.metadata()?)))
    }
}

fn permission_mode(metadata: &Metadata) -> u32 {
    #[cfg(unix)]
    {
        use cap_std::fs::PermissionsExt as _;
        metadata.permissions().mode() & 0o7777
    }
    #[cfg(windows)]
    {
        u32::from(metadata.permissions().readonly())
    }
}

fn components(path: &Path) -> Result<VecDeque<OsString>> {
    let mut out = VecDeque::new();
    for part in path.components() {
        match part {
            Component::Normal(part) => out.push_back(part.to_owned()),
            Component::ParentDir => out.push_back(OsString::from("..")),
            Component::CurDir => {}
            _ => bail!("invalid adoption path {}", path.display()),
        }
    }
    Ok(out)
}

fn optional<T>(result: std::io::Result<T>) -> std::io::Result<Option<T>> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

struct LoadedText {
    node: Node,
    text: String,
    mode: u32,
}

impl LoadedText {
    fn personal_link(&self, target: &Path) -> Result<AdoptionLink> {
        Ok(AdoptionLink {
            resolved: ResolvedLink::PersonalFile {
                file: ResolvedFile::new(self.text.as_bytes(), self.mode),
                target: target
                    .to_str()
                    .context("invalid personal file link target")?
                    .into(),
                resolved_path: self.node.path.clone(),
            },
            symlink_hops: self.node.symlink_hops,
        })
    }
}

fn load_personal_file(home: &Home, path: &Path, is_windows: bool) -> Result<Option<LoadedText>> {
    let extension = path.extension();
    let Some(node) = home.resolve_checked(path, |candidate, leaf| {
        ensure!(
            candidate.as_os_str().is_ascii(),
            "{NON_ASCII_PERSONAL_NAME}"
        );
        if location_of(candidate).is_none() {
            ensure_rule_source(candidate, leaf)?;
        }
        ensure!(
            !candidate
                .iter()
                .any(|part| part.to_str().is_some_and(|part| {
                    [
                        ".git",
                        ".hg",
                        ".svn",
                        ".jj",
                        ".ssh",
                        ".aws",
                        ".gnupg",
                        ".credentials",
                    ]
                    .iter()
                    .any(|blocked| part.eq_ignore_ascii_case(blocked))
                })),
            "{} points into private configuration or version-control data",
            path.display()
        );
        ensure!(
            !leaf || candidate.extension() == extension,
            "{} links to a different file format",
            path.display()
        );
        Ok(())
    })?
    else {
        return Ok(None);
    };
    ensure!(
        node.symlink_hops == 0 || node.link.is_some(),
        "{} has a symlinked parent",
        path.display()
    );
    ensure!(
        symlink_replacement_supported(is_windows) || node.link.is_none(),
        "Windows cannot replace a linked command or subagent; this file stays in place"
    );
    if node.link.is_some() {
        #[cfg(target_os = "macos")]
        {
            let parent = home
                .dir
                .open_dir_nofollow(path.parent().context("missing link parent")?)?;
            crate::rulesync_personal_files::require_plain_macos_link(
                &parent,
                Path::new(path.file_name().context("missing link name")?),
            )
            .context("could not preserve this command or subagent link's ACL")?;
        }
        home.check_personal_directories(node.path.parent().context("missing link parent")?)?;
    }
    let (bytes, mode) = home.read_file_checked(
        &node,
        MAX_FILE_BYTES,
        "the 1 MiB personal file limit",
        true,
        |file, metadata| {
            #[cfg(windows)]
            let _ = file;
            ensure!(
                !is_windows || !metadata.permissions().readonly(),
                "Windows cannot safely replace this read-only command or subagent"
            );
            ensure!(
                node.link.is_some() || directory_entry_identity(metadata).is_some(),
                "the file has multiple hard links or its identity cannot be verified. Adopting it could break the link"
            );
            if node.link.is_some() {
                let parent = node.path.parent().context("missing link parent")?;
                let parent = if parent.as_os_str().is_empty() {
                    home.dir.try_clone()?
                } else {
                    home.dir.open_dir_nofollow(parent)?
                };
                require_ascii_entry_name(
                    &parent,
                    node.path.file_name().context("missing link name")?,
                    metadata,
                )?;
            }
            #[cfg(unix)]
            crate::rulesync_personal_files::require_plain_unix_acl(file)
                .context("could not preserve this command or subagent's ACL")?;
            Ok(())
        },
    )?;
    let text = String::from_utf8(bytes).context("command or subagent file is not UTF-8")?;
    ensure!(
        !text.contains('\0'),
        "command or subagent file contains a NUL"
    );
    Ok(Some(LoadedText { node, text, mode }))
}

#[derive(Default)]
pub(super) struct PersonalFileDiscovery {
    is_windows: bool,
    pub files: BTreeMap<PathBuf, AdoptionFile>,
    links: BTreeMap<PathBuf, AdoptionLink>,
    sources: BTreeSet<PathBuf>,
    skipped: BTreeMap<PathBuf, AdoptionSkip>,
}

struct KnownPersonalFiles<'a> {
    paths: &'a BTreeSet<PathBuf>,
    entries: BTreeSet<(u64, u64)>,
}

impl<'a> KnownPersonalFiles<'a> {
    fn new(home: &Home, paths: &'a BTreeSet<PathBuf>) -> Self {
        let entries = paths
            .iter()
            .filter_map(|path| {
                let parent = home.resolve(path.parent()?).ok()??;
                if parent.symlink_hops != 0 || !parent.metadata.is_dir() {
                    return None;
                }
                let folder = home.dir.open_dir_nofollow(&parent.path).ok()?;
                let metadata = folder.symlink_metadata(path.file_name()?).ok()?;
                directory_entry_identity(&metadata)
            })
            .collect();
        Self { paths, entries }
    }

    fn contains(&self, home: &Home, path: &Path) -> bool {
        self.paths.contains(path)
            || (!self.entries.is_empty()
                && home
                    .dir
                    .symlink_metadata(path)
                    .ok()
                    .and_then(|metadata| directory_entry_identity(&metadata))
                    .is_some_and(|identity| self.entries.contains(&identity)))
    }
}

impl PersonalFileDiscovery {
    pub(super) fn add_to(self, adoption: &mut Adoption) -> Result<()> {
        for (path, file) in self.files {
            let AdoptionEntry::File(bytes) = &file.after else {
                bail!("missing personal source for {}", path.display());
            };
            adoption.personal_files.insert(path.clone(), bytes.clone());
            record_file(&mut adoption.files, path, file)?;
        }
        adoption.links.extend(self.links);
        adoption.sources.extend(self.sources);
        adoption.skipped_personal_files = self.skipped;
        adoption.includes_personal_files = true;
        Ok(())
    }

    fn scan(
        &mut self,
        home: &Home,
        spec: PersonalFileLocation,
        directory: &Path,
        known: &KnownPersonalFiles<'_>,
    ) -> Result<()> {
        let Some(node) = home.resolve(directory)? else {
            return Ok(());
        };
        if !node.metadata.is_dir() && directory != Path::new(spec.directory) {
            return Ok(());
        }
        ensure!(
            node.symlink_hops == 0,
            "the directory is linked. A byte copy cannot replace that link without hiding its other entries"
        );
        home.check_personal_directories(directory)?;
        for name in home.names(&node)? {
            let path = directory.join(&name);
            let already_known = known.contains(home, &path);
            if !name.is_ascii() {
                self.skipped.insert(
                    PathBuf::from(path.to_string_lossy().into_owned()),
                    AdoptionSkip::new(Code::PersonalName, NON_ASCII_PERSONAL_NAME),
                );
                continue;
            }
            if already_known {
                continue;
            }
            let name = name.to_str().context("ASCII personal file name")?;
            if name.starts_with('.') {
                continue;
            }
            let result = if spec.file_name_matches(name) {
                self.scan_file(home, spec, &path)
            } else if spec.nested
                && home
                    .dir
                    .symlink_metadata(&path)
                    .is_ok_and(|node| node.is_dir() || node.is_symlink())
            {
                self.scan(home, spec, &path, known)
            } else {
                continue;
            };
            if let Err(error) = result {
                self.skipped.insert(
                    path,
                    AdoptionSkip::new(Code::PersonalUnreadable, format!("{error:#}")),
                );
            }
        }
        Ok(())
    }

    fn scan_file(&mut self, home: &Home, spec: PersonalFileLocation, path: &Path) -> Result<()> {
        ensure!(
            spec.name_at(path).is_some(),
            "the file name is unsafe for a tool destination"
        );
        let Some(file) = load_personal_file(home, path, self.is_windows)? else {
            return Ok(());
        };
        let before = if let Some(target) = &file.node.link {
            self.links
                .insert(path.to_owned(), file.personal_link(target)?);
            AdoptionEntry::Symlink {
                target: target.clone(),
                bytes: Some(file.text.as_bytes().to_vec()),
            }
        } else {
            AdoptionEntry::File(file.text.as_bytes().to_vec())
        };
        self.sources.extend([path.to_owned(), file.node.path]);
        record_file(
            &mut self.files,
            path.to_owned(),
            AdoptionFile {
                before,
                after: AdoptionEntry::File(file.text.into_bytes()),
            },
        )
    }
}

pub(super) fn discover_personal_files<'a>(
    home: &Path,
    tools: impl IntoIterator<Item = &'a str>,
    known: &BTreeSet<PathBuf>,
) -> Result<PersonalFileDiscovery> {
    discover_personal_files_with_platform(home, tools, known, cfg!(windows))
}

fn discover_personal_files_with_platform<'a>(
    home: &Path,
    tools: impl IntoIterator<Item = &'a str>,
    known: &BTreeSet<PathBuf>,
    is_windows: bool,
) -> Result<PersonalFileDiscovery> {
    let home = Home::open(home)?;
    let known = KnownPersonalFiles::new(&home, known);
    let tools: BTreeSet<_> = tools.into_iter().collect();
    let mut discovery = PersonalFileDiscovery {
        is_windows,
        ..PersonalFileDiscovery::default()
    };
    for spec in LOCATIONS
        .iter()
        .copied()
        .filter(|spec| tools.contains(spec.tool))
    {
        let path = Path::new(spec.directory);
        if let Err(error) = discovery.scan(&home, spec, path, &known) {
            discovery.skipped.insert(
                path.to_owned(),
                AdoptionSkip::new(Code::PersonalUnreadable, format!("{error:#}")),
            );
        }
    }
    if tools.contains("antigravity-ide") {
        for folder in [
            ".gemini/config/workflows",
            ".gemini/antigravity/global_workflows",
        ] {
            let path = Path::new(folder);
            if optional(home.dir.symlink_metadata(path))?.is_some() {
                discovery.skipped.insert(path.to_owned(), AdoptionSkip::new(Code::LegacyWorkflow, "Antigravity generates commands as skills. Legacy workflows can collide with existing skill folders."));
            }
        }
    }
    Ok(discovery)
}

fn load_text(
    home: &Home,
    path: &Path,
    sources: &mut BTreeSet<PathBuf>,
    check_destination_access: bool,
) -> Result<Option<LoadedText>> {
    let relative = home.relative_target(path)?;
    let mut format = None;
    let mut check = |candidate: &Path, leaf: bool| {
        ensure_rule_source(candidate, leaf)?;
        if leaf {
            format = RuleSourceFormat::from_path(candidate).or(format);
        }
        Ok(())
    };
    check(relative, true)?;
    let Some(node) = home.resolve_checked(relative, check)? else {
        return Ok(None);
    };
    let (bytes, mode) = home.read_file(
        &node,
        MAX_RULE_BYTES,
        "the rule file import size limit",
        check_destination_access,
    )?;
    let text = String::from_utf8(bytes)
        .with_context(|| format!("{} is not readable UTF-8", path.display()))?;
    if let Some(format) = format {
        ensure!(
            format.is_rule_text(&text),
            "{} is a tool configuration file or cannot be checked for configuration keys",
            path.display()
        );
    }
    sources.extend([relative.to_path_buf(), node.path.clone()]);
    Ok(Some(LoadedText { node, text, mode }))
}

fn ensure_rule_source(path: &Path, leaf: bool) -> Result<()> {
    let mut components = path.iter();
    let tool_hooks = components
        .next()
        .and_then(|part| part.to_str())
        .is_some_and(|part| {
            part.eq_ignore_ascii_case(".claude") || part.eq_ignore_ascii_case(".codex")
        })
        && components
            .next()
            .and_then(|part| part.to_str())
            .is_some_and(|part| part.eq_ignore_ascii_case("hooks"));
    let settings_file = leaf
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| {
                let name = name.to_ascii_lowercase();
                matches!(name.as_str(), ".claude.json" | "config.toml")
                    || (name.starts_with("settings") && name.ends_with(".json"))
            });
    ensure!(
        !tool_hooks && !settings_file,
        "{} is a tool configuration file",
        path.display()
    );
    Ok(())
}

#[derive(Clone, Copy)]
enum RuleSourceFormat {
    Json,
    Toml,
}

impl RuleSourceFormat {
    fn from_path(path: &Path) -> Option<Self> {
        let extension = path.extension()?.to_str()?;
        if extension.eq_ignore_ascii_case("json") {
            Some(Self::Json)
        } else if extension.eq_ignore_ascii_case("toml") {
            Some(Self::Toml)
        } else {
            None
        }
    }

    fn is_rule_text(self, text: &str) -> bool {
        match self {
            Self::Json => crate::rulesync_settings::parse_jsonc_value(text.as_bytes())
                .is_ok_and(|value| !json_has_settings(&value)),
            Self::Toml => text
                .parse::<toml::Value>()
                .is_ok_and(|value| !toml_has_settings(&value)),
        }
    }
}

fn is_settings_key(key: &str) -> bool {
    ["mcpServers", "mcp_servers", "hooks", "env"]
        .iter()
        .any(|name| key.eq_ignore_ascii_case(name))
}

fn json_has_settings(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(values) => values
            .iter()
            .any(|(key, value)| is_settings_key(key) || json_has_settings(value)),
        serde_json::Value::Array(values) => values.iter().any(json_has_settings),
        _ => false,
    }
}

fn toml_has_settings(value: &toml::Value) -> bool {
    match value {
        toml::Value::Table(values) => values
            .iter()
            .any(|(key, value)| is_settings_key(key) || toml_has_settings(value)),
        toml::Value::Array(values) => values.iter().any(toml_has_settings),
        _ => false,
    }
}

type RuleDiscovery = (
    String,
    BTreeMap<String, String>,
    BTreeMap<PathBuf, AdoptionFile>,
    BTreeMap<PathBuf, AdoptionLink>,
    bool,
    BTreeMap<PathBuf, AdoptionSkip>,
    Option<BTreeSet<String>>,
    BTreeSet<PathBuf>,
    BTreeMap<String, BTreeSet<PathBuf>>,
    BTreeMap<String, crate::rulesync_personal::ReadWhenNeeded>,
    BTreeMap<PathBuf, AdoptionSkip>,
    BTreeMap<String, BTreeSet<String>>,
);

/// A tool's rule file, its text, and the text of each file it imported.
type RuleText = (PathBuf, Option<String>, BTreeMap<PathBuf, String>);

struct RuleInput<'a> {
    tool: &'a str,
    path: &'a Path,
    file: Option<LoadedText>,
    body: String,
    sources: BTreeMap<PathBuf, String>,
    generated: bool,
    skip: Option<AdoptionSkip>,
    imported: BTreeMap<PathBuf, String>,
}

fn discover_rules(
    home: &Home,
    targets: &[AdoptionTarget],
    saved_rules: Option<(&str, &BTreeSet<PathBuf>)>,
    sources: &mut BTreeSet<PathBuf>,
    is_windows: bool,
    credentials: &mut BTreeMap<PathBuf, RuleCredentialLocation>,
    own_lines: fn(&str, &str) -> String,
) -> Result<RuleDiscovery> {
    let mut inputs = Vec::new();
    let mut referenced = BTreeSet::new();
    let saved_shared = saved_rules.map(|(shared, _)| shared);
    for target in targets {
        let Some(path) = target.rules_path.as_deref() else {
            continue;
        };
        let mut input = RuleInput {
            tool: &target.tool,
            path,
            file: None,
            body: String::new(),
            sources: BTreeMap::new(),
            generated: false,
            skip: None,
            imported: BTreeMap::new(),
        };
        if saved_rules.is_some_and(|(_, imported_paths)| imported_paths.contains(path)) {
            input.skip = Some(referenced_rule_skip());
            inputs.push(input);
            continue;
        }
        #[cfg(windows)]
        if let Err(error) =
            home.windows_tool_directory(path.parent().context("tool file has no parent")?)
        {
            if error.kind() != ErrorKind::Unsupported {
                return Err(error.into());
            }
            input.skip = Some(AdoptionSkip::new(Code::RuleUnavailable, error.to_string()));
            inputs.push(input);
            continue;
        }
        if let Some(parent) = path.parent().filter(|path| !path.as_os_str().is_empty()) {
            if let Some(node) = home.resolve(parent)? {
                ensure!(
                    node.symlink_hops == 0,
                    "{} has a symlinked parent",
                    path.display()
                );
            }
        }
        let linked =
            optional(home.dir.symlink_metadata(path))?.is_some_and(|entry| entry.is_symlink());
        if linked && (saved_shared.is_some() || !symlink_replacement_supported(is_windows)) {
            let reason = if saved_shared.is_some() {
                "This linked rule file stays in place. Copy the rules into the tool file to bring them in."
            } else {
                "Windows cannot replace a linked rule file; this rule stays in place"
            };
            input.skip = Some(AdoptionSkip::new(Code::LinkedRule, reason));
            if saved_shared.is_some() {
                inputs.push(input);
                continue;
            }
        }
        let current = load_text(home, path, sources, input.skip.is_none());
        #[cfg(windows)]
        if let Err(error) = &current {
            if error
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == ErrorKind::Unsupported)
            {
                input.skip = Some(AdoptionSkip::new(
                    Code::RuleUnavailable,
                    format!("{error:#}"),
                ));
                inputs.push(input);
                continue;
            }
        }
        let Some(file) = current? else {
            inputs.push(input);
            continue;
        };
        if record_rule_credentials(credentials, path, Some(input.tool), &file.text) {
            input.skip = Some(credential_rule_skip());
        } else {
            let claude = matches!(input.tool, "claudecode" | "claude-code");
            let cursor_body =
                if input.tool == "cursor" && path == Path::new(".cursor/rules/wenlan.mdc") {
                    cursor_rule_body(&file.text).unwrap_or(&file.text)
                } else {
                    &file.text
                };
            let header = generated_header(cursor_body);
            let mut imports = RuleImports {
                home,
                sources,
                referenced: &mut referenced,
                credentials,
                stack: BTreeSet::new(),
                remaining: MAX_CLAUDE_IMPORTS,
                loaded: BTreeMap::new(),
            };
            input.body = match saved_rules {
                None if claude => {
                    imports.expand(&file.node.path, &file.text, &mut input.sources, false)?
                }
                Some((saved, imported)) if claude => {
                    without_saved_imports(home, &file.node.path, &file.text, saved, imported)?
                }
                _ => cursor_body.to_owned(),
            };
            if let Some((_, Some(source))) = header {
                if saved_shared.is_none() {
                    let import = import_path(&file.node.path, source);
                    let (source_path, source) = imports.load(&import)?.with_context(|| {
                        format!("generated rule source {} is missing", import.display())
                    })?;
                    let source = if claude {
                        imports.expand(&source_path, &source, &mut input.sources, false)?
                    } else {
                        source
                    };
                    let body =
                        generated_header(&input.body).map_or(input.body.as_str(), |(rest, _)| rest);
                    let overlay = without_shared(&source, body);
                    input.body.clone_from(&source);
                    append_text(&mut input.body, &overlay);
                    input.sources.insert(source_path, source);
                } else {
                    input.body = generated_header(&input.body)
                        .map_or(input.body.as_str(), |(rest, _)| rest)
                        .to_owned();
                }
                input.generated = true;
            }
            input.body = crate::skill_grow::without_memory_pointer(&input.body);
            for source in input.sources.values_mut() {
                *source = crate::skill_grow::without_memory_pointer(source);
            }
            if linked && input.sources.is_empty() {
                input
                    .sources
                    .insert(file.node.path.clone(), input.body.clone());
            }
            if linked {
                imports.referenced.insert(file.node.path.clone());
            }
            input.imported = std::mem::take(&mut imports.loaded);
        }
        input.file = Some(file);
        inputs.push(input);
    }
    let mut candidates = BTreeMap::new();
    for input in &inputs {
        for (path, text) in &input.sources {
            candidates.insert(path, text);
        }
    }
    let chosen = shared_candidate(&candidates, &inputs);
    let shared_source = chosen.as_ref().map(|(path, _)| path.clone());
    let mut rule_line_files = BTreeMap::<String, BTreeSet<String>>::new();
    for input in inputs.iter().filter(|input| input.skip.is_none()) {
        let own = input.file.iter().map(|file| {
            let body = match input.tool {
                "cursor" => cursor_rule_body(&file.text),
                _ => None,
            };
            (input.tool.to_owned(), body.unwrap_or(&file.text))
        });
        let imported = input.imported.iter().map(|(path, text)| {
            let tool = targets
                .iter()
                .find(|target| target.rules_path.as_ref() == Some(path))
                .map(|target| target.tool.clone());
            let name = || path.file_name().unwrap_or_default().to_string_lossy();
            (tool.unwrap_or_else(|| name().into_owned()), text.as_str())
        });
        for (from, text) in own.chain(imported) {
            for line in text.lines().map(str::trim).filter(|line| !line.is_empty()) {
                rule_line_files
                    .entry(line.to_owned())
                    .or_default()
                    .insert(from.clone());
            }
        }
    }
    let loaded_by_tool = inputs
        .iter()
        .map(|input| {
            let loaded = input.imported.keys().cloned().collect();
            (input.tool.to_owned(), loaded)
        })
        .collect();
    // Each tool's rule file, its text and what it imported, for pointers.
    let rule_texts: BTreeMap<String, RuleText> = inputs
        .iter()
        .map(|input| {
            (
                input.tool.to_owned(),
                (
                    input.path.to_owned(),
                    input.file.as_ref().map(|file| file.text.clone()),
                    input.imported.clone(),
                ),
            )
        })
        .collect();
    let mut shared = saved_shared.map_or_else(
        || chosen.map(|(_, text)| text).unwrap_or_default(),
        str::to_owned,
    );
    let mut overlays = BTreeMap::new();
    let mut previous = BTreeMap::new();
    let mut links = BTreeMap::new();
    let mut skipped_rules = BTreeMap::new();
    let mut codex_sync_replaced = false;
    let mut claude_imported_rules = None;
    for mut input in inputs {
        if matches!(input.tool, "codexcli" | "codex") {
            if !shared.is_empty() && input.sources.is_empty() && !input.generated {
                if let Some((body, None)) = generated_header(&input.body) {
                    // Older generated copies name their generator only. The
                    // shared text comes from another tool's actual reference.
                    if without_shared(&shared, body) != body {
                        input.body = body.to_owned();
                        input.generated = true;
                    }
                }
            }
            codex_sync_replaced |= input.generated;
        }
        if matches!(input.tool, "claudecode" | "claude-code") {
            // The imported text is part of the saved shared or tool layer.
            claude_imported_rules = Some(BTreeSet::new());
        }
        let overlay = own_lines(&shared, &input.body);
        overlays
            .entry(input.tool.to_owned())
            .and_modify(|existing: &mut String| *existing = merge_variants(existing, &overlay))
            .or_insert(overlay);
        if referenced.contains(input.path) {
            input.skip = Some(referenced_rule_skip());
        }
        if let Some(skip) = input.skip {
            skipped_rules.insert(input.path.to_owned(), skip);
            continue;
        }
        let before = input
            .file
            .map_or(AdoptionEntry::Missing, |file| match file.node.link {
                Some(target) => {
                    let bytes = file.text.into_bytes();
                    links.insert(
                        input.path.to_owned(),
                        AdoptionLink::rule(&bytes, file.mode, file.node.symlink_hops),
                    );
                    AdoptionEntry::Symlink {
                        target,
                        bytes: Some(bytes),
                    }
                }
                None => AdoptionEntry::File(file.text.into_bytes()),
            });
        previous.insert((input.tool, input.path), before);
    }
    let mut read_when_needed = BTreeMap::new();
    let mut skipped_pointers = BTreeMap::new();
    if saved_shared.is_none() {
        // A first import brings pointed files in; adding a tool later keeps
        // its lines as written.
        let tool_files = rule_texts.values().map(|(path, _, _)| path);
        let folders = tool_files
            .clone()
            .chain(shared_source.as_ref())
            .filter_map(|path| path.parent().map(Path::to_path_buf));
        let rule_files = tool_files
            .chain(&referenced)
            .chain(shared_source.as_ref())
            .cloned();
        let skill_folders = targets
            .iter()
            .filter_map(|target| target.skills_path.clone())
            .chain([PathBuf::from(AGENT_SKILLS_DIR)]);
        let mut pointed =
            pointed_files::PointedFiles::new(home, folders, rule_files, skill_folders);
        let all_imported: Vec<(&Path, &str)> = rule_texts
            .values()
            .flat_map(|(_, _, imported)| imported.iter())
            .map(|(path, text)| (path.as_path(), text.as_str()))
            .collect();
        if let Some(source) = &shared_source {
            let own = rule_texts
                .values()
                .find_map(|(path, text, imported)| {
                    imported
                        .get(source)
                        .or(text.as_ref().filter(|_| path == source))
                })
                .map_or(shared.as_str(), String::as_str)
                .to_owned();
            let origin = pointed_files::Origin {
                own: Some((source.as_path(), own.as_str())),
                imported: all_imported.clone(),
            };
            shared = pointed.follow(&origin, &shared, None);
        }
        for (tool, overlay) in &mut overlays {
            let Some((path, text, imported)) = rule_texts.get(tool) else {
                continue;
            };
            let origin = pointed_files::Origin {
                own: text.as_deref().map(|text| (path.as_path(), text)),
                imported: imported
                    .iter()
                    .map(|(path, text)| (path.as_path(), text.as_str()))
                    .collect(),
            };
            *overlay = pointed.follow(&origin, overlay, Some(tool));
        }
        skipped_pointers = std::mem::take(&mut pointed.skipped);
        read_when_needed = pointed.items;
    }
    for path in credentials.keys() {
        skipped_rules
            .entry(path.clone())
            .or_insert_with(credential_rule_skip);
    }
    let mut files = BTreeMap::new();
    for ((tool, path), before) in previous {
        let after = personal_rule_body(&shared, &overlays[tool], tool, codex_sync_replaced);
        let after = if matches!(before, AdoptionEntry::Missing) && after.trim().is_empty() {
            // Record an enrolled target without creating an empty rule file.
            AdoptionEntry::Missing
        } else {
            AdoptionEntry::File(after.into_bytes())
        };
        record_file(&mut files, path.to_owned(), AdoptionFile { before, after })?;
    }
    Ok((
        shared,
        overlays,
        files,
        links,
        codex_sync_replaced,
        skipped_rules,
        claude_imported_rules,
        referenced,
        loaded_by_tool,
        read_when_needed,
        skipped_pointers,
        rule_line_files,
    ))
}

/// The shared rules among the files tools load: the only one, or, when a
/// tool loads several (an `@` file of the person's own next to the shared
/// rules), the only one that two or more tools load, or that another tool's
/// rule file also holds as written, line for line. Any other case names no
/// shared rules, and each tool keeps its whole file.
fn shared_candidate(
    candidates: &BTreeMap<&PathBuf, &String>,
    inputs: &[RuleInput],
) -> Option<(PathBuf, String)> {
    let found = |(path, text): (&&PathBuf, &&String)| ((*path).clone(), (*text).clone());
    if candidates.len() == 1 {
        return candidates.iter().next().map(found);
    }
    let mut shared = candidates.iter().filter(|(path, text)| {
        let loaded = inputs
            .iter()
            .filter(|input| input.sources.contains_key(**path))
            .count();
        loaded >= 2
            || inputs
                .iter()
                .any(|input| !input.sources.contains_key(**path) && holds_lines(&input.body, text))
    });
    match (shared.next(), shared.next()) {
        (Some(only), None) => Some(found(only)),
        _ => None,
    }
}

/// `body` holds `text` as whole lines: starting a line and ending one.
fn holds_lines(body: &str, text: &str) -> bool {
    let body = body.replace("\r\n", "\n");
    let text = text.replace("\r\n", "\n");
    let text = text.trim_end_matches('\n');
    !text.trim().is_empty()
        && std::iter::once(0)
            .chain(body.match_indices('\n').map(|(at, _)| at + 1))
            .any(|at| {
                body[at..].starts_with(text)
                    && body[at + text.len()..]
                        .chars()
                        .next()
                        .is_none_or(|c| c == '\n')
            })
}

fn referenced_rule_skip() -> AdoptionSkip {
    AdoptionSkip::new(
        Code::SharedReadOnly,
        "The referenced rule source stays in place",
    )
}

/// Read a leading generated-file comment. Generator names are metadata;
/// only a declared source path is an import.
pub(crate) fn generated_header(text: &str) -> Option<(&str, Option<&str>)> {
    let comment = text.trim_start().strip_prefix("<!--")?;
    let (header, body) = comment.split_once("-->")?;
    let header = header.trim();
    let source = if let Some(path) = header.strip_prefix("Generated from ") {
        Some(path)
    } else {
        let generator = header.strip_prefix("Generated by ")?;
        generator
            .split_once("Source:")
            .or_else(|| generator.split_once(" from "))
            .map(|(_, path)| path)
    };
    let source = source
        .map(|value| {
            let value = value.trim();
            for (open, close) in [('`', '`'), ('"', '"'), ('\'', '\''), ('<', '>')] {
                if let Some(path) = value
                    .strip_prefix(open)
                    .and_then(|value| value.split_once(close))
                {
                    return path.0;
                }
            }
            value.trim_end_matches('.')
        })
        .filter(|path| !path.is_empty());
    Some((
        body.strip_prefix("\r\n")
            .or_else(|| body.strip_prefix('\n'))
            .unwrap_or(body),
        source,
    ))
}

struct RuleImports<'a> {
    home: &'a Home,
    sources: &'a mut BTreeSet<PathBuf>,
    referenced: &'a mut BTreeSet<PathBuf>,
    credentials: &'a mut BTreeMap<PathBuf, RuleCredentialLocation>,
    stack: BTreeSet<PathBuf>,
    remaining: usize,
    /// Each file this input imported, as read, for pointer origins.
    loaded: BTreeMap<PathBuf, String>,
}

impl RuleImports<'_> {
    fn load(&mut self, path: &Path) -> Result<Option<(PathBuf, String)>> {
        ensure!(
            self.remaining > 0,
            "too many rule imports at {}",
            path.display()
        );
        self.remaining -= 1;
        let Some(file) = load_text(self.home, path, self.sources, false)? else {
            return Ok(None);
        };
        self.referenced.insert(file.node.path.clone());
        let (safe, lines) = shared_rule_lines(&file.text);
        self.loaded.insert(file.node.path.clone(), safe.clone());
        if !lines.is_empty() {
            self.credentials.insert(
                file.node.path.clone(),
                RuleCredentialLocation { tool: None, lines },
            );
        }
        Ok(Some((file.node.path, safe)))
    }

    fn expand(
        &mut self,
        path: &Path,
        text: &str,
        candidates: &mut BTreeMap<PathBuf, String>,
        referenced: bool,
    ) -> Result<String> {
        ensure!(
            self.stack.len() <= 5,
            "Claude rule imports exceed five levels at {}",
            path.display()
        );
        ensure!(
            self.stack.insert(path.to_owned()),
            "Claude rule import cycle at {}",
            path.display()
        );
        let mut body = String::new();
        let mut copied_to = 0;
        for (range, import) in claude_imports(text) {
            let import_file = import_path(path, import);
            let Some((imported_path, imported)) = self.load(&import_file)? else {
                // An unresolved bare @mention is ordinary prose.
                ensure!(
                    !looks_like_import_path(import),
                    "Claude rule import {} is missing",
                    import_file.display()
                );
                continue;
            };
            let expanded = self.expand(&imported_path, &imported, candidates, true)?;
            body.push_str(&text[copied_to..range.start]);
            body.push_str(&expanded);
            let ending = &text[range.end..];
            let ending = if ending.starts_with("\r\n") {
                "\r\n"
            } else if ending.starts_with('\n') {
                "\n"
            } else {
                ""
            };
            if !expanded.is_empty() && !expanded.ends_with('\n') {
                body.push_str(ending);
            }
            copied_to = range.end + ending.len();
            ensure!(
                body.len() as u64 <= MAX_RULE_BYTES,
                "expanded Claude rules exceed the import size limit at {}",
                path.display()
            );
        }
        body.push_str(&text[copied_to..]);
        ensure!(
            body.len() as u64 <= MAX_RULE_BYTES,
            "expanded Claude rules exceed the import size limit at {}",
            path.display()
        );
        self.stack.remove(path);
        if referenced && copied_to == 0 {
            candidates.insert(path.to_owned(), body.clone());
        }
        Ok(body)
    }
}

fn credential_rule_skip() -> AdoptionSkip {
    AdoptionSkip::new(
        Code::RuleUnavailable,
        CREDENTIAL_FILE_REASON.trim_end_matches('.'),
    )
}

fn symlink_replacement_supported(is_windows: bool) -> bool {
    !is_windows
}

pub(super) fn personal_rule_body(
    shared: &str,
    overlay: &str,
    tool: &str,
    codex_sync_replaced: bool,
) -> String {
    let mut text = String::new();
    if codex_sync_replaced && matches!(tool, "codexcli" | "codex") {
        text.push_str(CODEX_MANAGED_HEADER);
        text.push_str("\n\n");
    }
    append_text(&mut text, shared);
    append_text(&mut text, overlay);
    text
}

fn claude_imports(text: &str) -> Vec<(std::ops::Range<usize>, &str)> {
    use pulldown_cmark::{Event, Parser, Tag};

    let literal = Parser::new(text)
        .into_offset_iter()
        .filter_map(|(event, range)| match event {
            Event::Start(Tag::CodeBlock(_))
            | Event::Code(_)
            | Event::Html(_)
            | Event::InlineHtml(_) => Some(range),
            _ => None,
        })
        .collect::<Vec<_>>();
    crate::skill_grow::lines_outside_code_fences(text)
        .into_iter()
        .filter_map(|(range, line)| {
            let import = line.trim().strip_prefix('@')?;
            let offset = range.start + (line.len() - line.trim_start().len());
            (!import.is_empty()
                && !import.contains(char::is_whitespace)
                && !literal.iter().any(|code| code.contains(&offset)))
            .then_some((range, import))
        })
        .collect()
}

/// On a setup adopted earlier, an `@` line that loads a file the first
/// adoption read the shared rules from stands for those rules, as it did
/// then. So does one that loads a file holding only saved shared rules, at
/// least half of them: a setup adopted before 0.22.8 recorded no such file.
/// Drop it, so the shared rules are written once and not also loaded again
/// through the import. Other `@` lines stay as the tool's own lines.
fn without_saved_imports(
    home: &Home,
    path: &Path,
    text: &str,
    shared: &str,
    imported: &BTreeSet<PathBuf>,
) -> Result<String> {
    let mut body = text.to_owned();
    for (range, import) in claude_imports(text).into_iter().rev() {
        let file = import_path(path, import);
        let Ok(relative) = home.relative_target(&file) else {
            continue;
        };
        let resolved = home
            .resolve_checked(relative, ensure_rule_source)
            .ok()
            .flatten()
            .map(|node| node.path);
        let recorded =
            imported.contains(relative) || resolved.is_some_and(|path| imported.contains(&path));
        let holds_shared = || {
            load_text(home, &file, &mut BTreeSet::new(), false)
                .ok()
                .flatten()
                .is_some_and(|loaded| holds_most_shared_lines(&loaded.text, shared))
        };
        if recorded || holds_shared() {
            let rest = &text[range.end..];
            let ending = if rest.starts_with("\r\n") {
                2
            } else {
                usize::from(rest.starts_with('\n'))
            };
            body.replace_range(range.start..range.end + ending, "");
        }
    }
    Ok(body)
}

/// Whether a file is the shared rules: every rule line in it is a shared
/// rule, and it holds at least half of them. A file with any line of its own
/// is the person's: dropping the line that loads it would stop those lines
/// reaching the tool, so it stays. Headings, code fence lines and horizontal
/// rules say nothing about which file it is, so they don't count.
fn holds_most_shared_lines(text: &str, shared: &str) -> bool {
    let lines = |text: &str| -> BTreeSet<String> {
        let all = text.lines().map(str::trim).collect::<Vec<_>>();
        let mut in_fence = false;
        let mut kept = BTreeSet::new();
        for (line, heading) in all.iter().zip(markdown_headings(&all)) {
            if is_fence(line) {
                in_fence = !in_fence;
                continue;
            }
            if !line.is_empty() && !heading && (in_fence || !is_horizontal_rule(line)) {
                kept.insert((*line).to_owned());
            }
        }
        kept
    };
    let shared = lines(shared);
    let held = lines(text);
    let common = shared.intersection(&held).count();
    !shared.is_empty() && common == held.len() && common * 2 >= shared.len()
}

fn is_fence(line: &str) -> bool {
    let line = line.trim_start();
    line.starts_with("```") || line.starts_with("~~~")
}

/// Which of `lines` are Markdown headings: a `#` line is one only outside a
/// code block, and only when a space or the line's end follows the `#`s.
fn markdown_headings(lines: &[&str]) -> Vec<bool> {
    let mut in_fence = false;
    lines
        .iter()
        .map(|line| {
            let line = line.trim();
            if is_fence(line) {
                in_fence = !in_fence;
                return false;
            }
            let after_hashes = line.trim_start_matches('#');
            !in_fence
                && after_hashes.len() < line.len()
                && (after_hashes.is_empty() || after_hashes.starts_with(' '))
        })
        .collect()
}

/// A Markdown horizontal rule: three or more of one of `-`, `*` or `_`,
/// with spaces allowed between them.
fn is_horizontal_rule(line: &str) -> bool {
    let marks: String = line.chars().filter(|ch| *ch != ' ').collect();
    marks.len() >= 3
        && ['-', '*', '_']
            .iter()
            .any(|mark| marks.chars().all(|ch| ch == *mark))
}

fn looks_like_import_path(import: &str) -> bool {
    import.contains(['/', '\\']) || Path::new(import).extension().is_some()
}

fn import_path(path: &Path, import: &str) -> PathBuf {
    match import.strip_prefix("~/") {
        Some(path) => PathBuf::from(path),
        None => path.parent().unwrap_or(Path::new("")).join(import),
    }
}

/// The checkout render sits outside the tool home. Anchor paths that were
/// relative to Claude's native rule file so they still refer to that source.
pub fn checkout_claude_imports(home: &Path, overlay: &str, source: &str) -> Result<String> {
    let home = Home::open(home)?;
    let native: BTreeSet<_> = claude_imports(overlay)
        .into_iter()
        .map(|(_, import)| import)
        .filter(|import| {
            !import.starts_with("~/")
                && !Path::new(import).is_absolute()
                && home
                    .resolve_checked(&Path::new(".claude").join(import), ensure_rule_source)
                    .is_ok_and(|node| node.is_some_and(|node| node.metadata.is_file()))
        })
        .collect();
    let mut result = source.to_owned();
    for (range, import) in claude_imports(source).into_iter().rev() {
        if native.contains(import) {
            let start = range.start + source[range.clone()].find('@').expect("import marker") + 1;
            result.insert_str(start, "~/.claude/");
        }
    }
    Ok(result)
}

pub(super) fn append_text(out: &mut String, text: &str) {
    if !out.is_empty() && !out.ends_with('\n') && !text.is_empty() {
        out.push('\n');
    }
    out.push_str(text);
}

fn line_key(line: &str) -> &str {
    line.strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line)
}

/// Remove a copied shared block by occurrence. If an older generated file
/// includes hand edits in the block, align nonblank lines in sequence and keep
/// the unmatched ones. A repeated line outside that alignment survives.
pub fn without_shared(shared: &str, tool: &str) -> String {
    let shared = shared
        .split_inclusive('\n')
        .map(line_key)
        .collect::<Vec<_>>();
    if shared.is_empty() {
        return tool.to_owned();
    }
    let raw = tool.split_inclusive('\n').collect::<Vec<_>>();
    let keys = raw.iter().map(|line| line_key(line)).collect::<Vec<_>>();
    if let Some(at) = keys.windows(shared.len()).position(|block| block == shared) {
        return raw[..at]
            .iter()
            .chain(&raw[at + shared.len()..])
            .copied()
            .collect();
    }
    let shared = shared
        .into_iter()
        .filter(|line| !line.trim().is_empty())
        .collect::<Vec<_>>();
    let tool_nonblank = keys
        .into_iter()
        .enumerate()
        .filter(|(_, line)| !line.trim().is_empty())
        .collect::<Vec<_>>();
    let tool_keys = tool_nonblank
        .iter()
        .map(|(_, line)| *line)
        .collect::<Vec<_>>();
    let duplicates = crate::authorship::lcs_pairs(&shared, &tool_keys)
        .into_iter()
        .map(|(_, tool_line)| tool_nonblank[tool_line].0)
        .collect::<BTreeSet<_>>();
    raw.into_iter()
        .enumerate()
        .filter_map(|(at, line)| (!duplicates.contains(&at)).then_some(line))
        .collect()
}

/// A line as [`without_shared_kept`] compares it: the spacing inside it does
/// not count, its indent does.
fn kept_key(line: &str) -> String {
    let line = line_key(line).trim_end();
    let words = line.split_whitespace().collect::<Vec<_>>().join(" ");
    let indent = &line[..line.len() - line.trim_start().len()];
    format!("{indent}{words}")
}

/// A kept file's own lines, for a tool that takes the shared rules again.
/// A line that differs from a shared line only in the spacing inside it is
/// that shared line. Blank lines next to the shared text go with it, and two
/// own lines the shared text separated keep one blank line between them.
pub fn without_shared_kept(shared: &str, tool: &str) -> String {
    let key = kept_key;
    let shared = shared
        .split_inclusive('\n')
        .map(key)
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>();
    if shared.is_empty() {
        return tool.to_owned();
    }
    let raw = tool.split_inclusive('\n').collect::<Vec<_>>();
    let nonblank = raw
        .iter()
        .enumerate()
        .map(|(at, line)| (at, key(line)))
        .filter(|(_, line)| !line.is_empty())
        .collect::<Vec<_>>();
    let shared = shared.iter().map(String::as_str).collect::<Vec<_>>();
    let tool_keys = nonblank
        .iter()
        .map(|(_, line)| line.as_str())
        .collect::<Vec<_>>();
    // The shared text copied as one block is that block, wherever its lines
    // also appear elsewhere; otherwise its lines are aligned in order.
    let duplicates = match tool_keys
        .windows(shared.len())
        .position(|block| block == shared.as_slice())
    {
        Some(at) => (at..at + shared.len())
            .map(|line| nonblank[line].0)
            .collect::<BTreeSet<_>>(),
        None => crate::authorship::lcs_pairs(&shared, &tool_keys)
            .into_iter()
            .map(|(_, tool_line)| nonblank[tool_line].0)
            .collect(),
    };
    // Each gap of blank and shared lines around the tool's own lines.
    let mut own = String::new();
    let mut gap: Vec<&str> = Vec::new();
    let mut shared_in_gap = false;
    let mut after_own = false;
    for (at, line) in raw.iter().enumerate() {
        if duplicates.contains(&at) {
            shared_in_gap = true;
        } else if line.trim().is_empty() {
            gap.push(line);
        } else {
            if !shared_in_gap {
                own.extend(gap.drain(..));
            } else if after_own {
                own.extend(gap.first().copied());
            }
            gap.clear();
            shared_in_gap = false;
            after_own = true;
            own.push_str(line);
        }
    }
    if !shared_in_gap {
        own.extend(gap);
    }
    own
}

/// A kept file's own lines (found with [`without_shared_kept`]) without the
/// part Wenlan writes after them (`generated`), which a kept file still holds
/// from before it was kept. That part goes only where it is anchored: copied
/// as one block, or from the first of its headings onward. Lines before that
/// heading are the person's, even one that reads like a generated line. The
/// older heading over page rules is Wenlan's too (UX-SKILL-31): it anchors
/// the part as "My rules" does. A heading anchors only over a line Wenlan
/// writes; one with only the person's lines under it stays theirs.
pub fn kept_own_lines(generated: &str, own: &str) -> String {
    let keys = |text: &str| {
        text.split_inclusive('\n')
            .map(kept_key)
            .filter(|line| !line.is_empty())
            .collect::<Vec<_>>()
    };
    let generated_keys = keys(generated);
    if generated_keys.is_empty() {
        return own.to_owned();
    }
    if keys(own)
        .windows(generated_keys.len())
        .any(|block| block == generated_keys.as_slice())
    {
        return without_shared_kept(generated, own);
    }
    let older = generated_keys
        .iter()
        .filter(|line| line.trim_start().starts_with('#'))
        .filter_map(|line| {
            let level = line.trim_end_matches(|c: char| c != '#');
            (line[level.len()..].trim() == crate::skill_grow::TOOL_RULES_HEADING)
                .then(|| format!("{level} {}", crate::skill_grow::HOW_I_WORK_HEADING))
        })
        .collect::<BTreeSet<_>>();
    let headings = generated_keys
        .iter()
        .filter(|line| line.trim_start().starts_with('#'))
        .chain(&older)
        .collect::<BTreeSet<_>>();
    let lines = own.split_inclusive('\n').collect::<Vec<_>>();
    // A `#` line inside a code block is a line, not a heading.
    let heading_at = markdown_headings(&lines);
    // A heading anchors the part only over a line Wenlan writes; one with
    // only the person's lines under it is theirs.
    let written = generated_keys
        .iter()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<BTreeSet<_>>();
    let anchors = (0..lines.len())
        .filter(|at| heading_at[*at] && headings.contains(&kept_key(lines[*at])))
        .filter(|at| {
            (at + 1..lines.len())
                .take_while(|line| !heading_at[*line])
                .any(|line| written.contains(&kept_key(lines[line])))
        })
        .collect::<BTreeSet<_>>();
    let Some(&at) = anchors.first() else {
        return own.to_owned();
    };
    let blank = |line: &&str| line.trim().is_empty();
    let before = &lines[..lines[..at]
        .iter()
        .rposition(|line| !blank(line))
        .map_or(0, |last| last + 1)];
    // Only each anchored section, up to the next heading, holds Wenlan's
    // part; every other section stays as the person wrote it.
    let mut after = String::new();
    let mut index = at;
    while index < lines.len() {
        let end = (index + 1..lines.len())
            .find(|line| heading_at[*line])
            .unwrap_or(lines.len());
        let section = &lines[index..end];
        if anchors.contains(&index) {
            let skip = usize::from(older.contains(&kept_key(section[0])));
            let kept = without_shared_kept(generated, &section[skip..].concat());
            after.extend(
                kept.split_inclusive('\n')
                    .skip_while(|line| line.trim().is_empty()),
            );
        } else {
            after.push_str(&section.concat());
        }
        index = end;
    }
    let after = after
        .split_inclusive('\n')
        .skip_while(|line| line.trim().is_empty())
        .collect::<String>();
    match (before.is_empty(), after.is_empty()) {
        (true, _) => after,
        (false, true) => before.concat(),
        (false, false) => before.concat() + "\n" + &after,
    }
}

/// The adapter and its tool copy can each have unique edits. Align their
/// occurrences and join the gaps without turning headings or lines into sets.
fn merge_variants(adapter: &str, current: &str) -> String {
    if adapter == current {
        return current.to_owned();
    }
    let old = adapter.split_inclusive('\n').collect::<Vec<_>>();
    let new = current.split_inclusive('\n').collect::<Vec<_>>();
    let old_keys = old.iter().map(|line| line_key(line)).collect::<Vec<_>>();
    let new_keys = new.iter().map(|line| line_key(line)).collect::<Vec<_>>();
    let mut only_in_adapter = BTreeMap::new();
    for key in &old_keys {
        *only_in_adapter.entry(*key).or_insert(0usize) += 1;
    }
    for key in &new_keys {
        if let Some(count) = only_in_adapter.get_mut(key) {
            *count = count.saturating_sub(1);
        }
    }
    let mut append_adapter = |out: &mut String, lines: &[&str]| {
        for line in lines {
            let count = only_in_adapter
                .get_mut(line_key(line))
                .expect("counted adapter line");
            if *count > 0 {
                append_text(out, line);
                *count -= 1;
            }
        }
    };
    let mut out = String::new();
    let mut old_at = 0;
    let mut new_at = 0;
    for (left, right) in crate::authorship::lcs_pairs(&old_keys, &new_keys) {
        append_adapter(&mut out, &old[old_at..left]);
        for line in &new[new_at..=right] {
            append_text(&mut out, line);
        }
        old_at = left + 1;
        new_at = right + 1;
    }
    append_adapter(&mut out, &old[old_at..]);
    for line in &new[new_at..] {
        append_text(&mut out, line);
    }
    out
}

fn record_file(
    files: &mut BTreeMap<PathBuf, AdoptionFile>,
    path: PathBuf,
    file: AdoptionFile,
) -> Result<()> {
    ensure!(
        files.get(&path).is_none_or(|existing| existing == &file),
        "different adoption content for {}",
        path.display()
    );
    files.insert(path, file);
    Ok(())
}

/// An empty set that lives as long as any discovery.
fn no_paths() -> &'static BTreeSet<PathBuf> {
    static EMPTY: std::sync::OnceLock<BTreeSet<PathBuf>> = std::sync::OnceLock::new();
    EMPTY.get_or_init(BTreeSet::new)
}

struct SkillDiscovery<'a> {
    home: &'a Home,
    sources: &'a mut BTreeSet<PathBuf>,
    files: &'a mut BTreeMap<PathBuf, AdoptionFile>,
    links: &'a mut BTreeMap<PathBuf, AdoptionLink>,
    is_windows: bool,
    rule_sources: &'a BTreeSet<PathBuf>,
    /// Skill folders that are not the person's: left out unseen.
    not_the_persons: &'a BTreeSet<PathBuf>,
    skills: BTreeMap<(String, PathBuf), SkillTree>,
    locations: BTreeMap<PathBuf, Option<SkillUpstream>>,
    skipped: BTreeMap<PathBuf, AdoptionSkip>,
    credentials: BTreeMap<PathBuf, Option<String>>,
}

impl<'a> SkillDiscovery<'a> {
    fn new(
        home: &'a Home,
        sources: &'a mut BTreeSet<PathBuf>,
        files: &'a mut BTreeMap<PathBuf, AdoptionFile>,
        links: &'a mut BTreeMap<PathBuf, AdoptionLink>,
        is_windows: bool,
        rule_sources: &'a BTreeSet<PathBuf>,
    ) -> Self {
        Self {
            home,
            sources,
            files,
            links,
            is_windows,
            rule_sources,
            not_the_persons: no_paths(),
            skills: BTreeMap::new(),
            locations: BTreeMap::new(),
            skipped: BTreeMap::new(),
            credentials: BTreeMap::new(),
        }
    }

    fn scan(&mut self, path: &Path, tool: Option<&str>) -> Result<()> {
        let node = match self.home.resolve(path) {
            Ok(Some(node)) if node.symlink_hops == 0 => node,
            Ok(None) => return Ok(()),
            Ok(Some(_)) => {
                self.skipped.insert(
                    path.to_owned(),
                    AdoptionSkip::new(
                        Code::LinkedSkillsRoot,
                        "the skills directory is reached through a symlink",
                    ),
                );
                return Ok(());
            }
            Err(error) => {
                self.skipped.insert(
                    path.to_owned(),
                    AdoptionSkip::new(Code::SkillUnreadable, format!("{error:#}")),
                );
                return Ok(());
            }
        };
        #[cfg(windows)]
        if tool.is_some() {
            if let Err(error) = self.home.windows_tool_directory(path) {
                self.skipped.insert(
                    path.to_owned(),
                    AdoptionSkip::new(Code::SkillUnreadable, error.to_string()),
                );
                return Ok(());
            }
        }
        for name in self
            .home
            .names(&node)
            .with_context(|| format!("list skills in {}", path.display()))?
        {
            let skill_path = path.join(&name);
            let Some(name) = name.to_str() else {
                self.skipped.insert(
                    PathBuf::from(skill_path.to_string_lossy().into_owned()),
                    AdoptionSkip::new(
                        Code::SkillNameEncoding,
                        "the skill folder name is not UTF-8",
                    ),
                );
                continue;
            };
            if name.starts_with('.') || self.not_the_persons.contains(&skill_path) {
                continue;
            }
            if let Err(error) = self.scan_one(&skill_path, name, tool) {
                self.skipped.insert(
                    skill_path,
                    AdoptionSkip::new(Code::SkillUnreadable, format!("{error:#}")),
                );
            }
        }
        Ok(())
    }

    fn scan_one(&mut self, path: &Path, name: &str, tool: Option<&str>) -> Result<()> {
        let Some(node) = self.home.resolve(path)? else {
            return Ok(());
        };
        if !symlink_replacement_supported(self.is_windows) && tool.is_some() && node.link.is_some()
        {
            self.skipped.insert(
                path.to_owned(),
                AdoptionSkip::new(
                    Code::LinkedSkill,
                    "Windows cannot replace a linked skill directory; this skill stays in place",
                ),
            );
            return Ok(());
        }
        if !node.metadata.is_dir() {
            return Ok(());
        }
        if self.home.resolve(&node.path.join("SKILL.md"))?.is_none() {
            // A later SKILL.md must not make the existing contents look
            // like paths created after adoption.
            if tool.is_some() {
                self.skipped.insert(
                    path.to_owned(),
                    AdoptionSkip::new(
                        Code::SkillEntryMissing,
                        "This directory existed before adoption without a SKILL.md",
                    ),
                );
            }
            return Ok(());
        }
        // Leave an imported rule file in place even when it lives inside a
        // skill package that would otherwise be adopted.
        if tool.is_some()
            && self
                .rule_sources
                .iter()
                .any(|source| source.starts_with(path))
        {
            self.skipped.insert(path.to_owned(), referenced_rule_skip());
            return Ok(());
        }
        let mut key = (name.to_owned(), node.path.clone());
        if tool.is_some() && node.link.is_some() && !self.skills.contains_key(&key) {
            if let Some((shared, _)) = self
                .skills
                .iter()
                .find(|((_, source), tree)| source == &node.path && tree.skill.shared)
            {
                // A tool may link a shared skill under a local alias.
                key = shared.clone();
            }
        }
        let tree = match self.skills.entry(key) {
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::btree_map::Entry::Vacant(entry) => {
                let mut tree = SkillTree::read(self.home, &node, name, tool.is_some())?;
                if tree.credential_files.is_empty() {
                    tree.skill.upstream = skill_origin::discover(self.home, &node.path);
                }
                entry.insert(tree)
            }
        };
        if !tree.credential_files.is_empty() {
            self.credentials.extend(
                tree.credential_files
                    .iter()
                    .map(|file| (path.join(file), tool.map(str::to_owned))),
            );
            let files = tree
                .credential_files
                .iter()
                .map(|file| file.display().to_string())
                .collect::<Vec<_>>()
                .join(", ");
            self.skipped.insert(
                path.to_owned(),
                AdoptionSkip::new(
                    Code::SkillUnreadable,
                    format!("{CREDENTIAL_FILE_REASON} {files}"),
                ),
            );
            return Ok(());
        }
        self.sources.insert(path.to_owned());
        self.sources.extend(tree.sources.iter().cloned());
        tree.skill.shared |= path.parent() == Some(Path::new(AGENT_SKILLS_DIR));
        let Some(tool) = tool else {
            self.skipped.insert(
                path.to_owned(),
                AdoptionSkip::new(Code::SharedSkill, "Wenlan reads this shared source for the personal master and manages tool copies separately"),
            );
            return Ok(());
        };
        let copying_link = node.link.is_some();
        ensure!(
            !tree.nested_link,
            "the skill folder contains linked assets; replace those links with regular files before adopting it"
        );
        #[cfg(unix)]
        if copying_link {
            ensure!(
                std::iter::once(permission_mode(&node.metadata))
                    .chain(tree.dirs.values().copied())
                    .all(|mode| mode & 0o700 == 0o700),
                "a directory's permissions would prevent managing its copied skill files"
            );
        }
        tree.skill.targets.insert(tool.to_owned());
        tree.skill
            .locations
            .entry(tool.to_owned())
            .or_default()
            .insert(path.to_owned());
        if copying_link {
            self.links.insert(path.to_owned(), tree.link(&node));
        }
        record_file(
            self.files,
            path.to_owned(),
            AdoptionFile {
                before: node.link.map_or(AdoptionEntry::Directory, |target| {
                    AdoptionEntry::Symlink {
                        target,
                        bytes: None,
                    }
                }),
                after: AdoptionEntry::Directory,
            },
        )?;
        for dir in tree.dirs.keys() {
            record_file(
                self.files,
                path.join(dir),
                AdoptionFile {
                    before: if copying_link {
                        AdoptionEntry::Missing
                    } else {
                        AdoptionEntry::Directory
                    },
                    after: AdoptionEntry::Directory,
                },
            )?;
        }
        for (relative, bytes) in &tree.skill.files {
            record_file(
                self.files,
                path.join(relative),
                AdoptionFile {
                    before: if copying_link {
                        AdoptionEntry::Missing
                    } else {
                        AdoptionEntry::File(bytes.clone())
                    },
                    after: AdoptionEntry::File(bytes.clone()),
                },
            )?;
        }
        self.locations
            .insert(path.to_owned(), tree.skill.upstream.clone());
        Ok(())
    }

    fn finish(self) -> (Vec<AdoptedSkill>, BTreeMap<PathBuf, AdoptionSkip>) {
        let mut skills = self
            .skills
            .into_values()
            .filter(|tree| tree.credential_files.is_empty())
            .map(|tree| tree.skill)
            .collect::<Vec<_>>();
        skills.sort_by(|left, right| {
            left.name
                .cmp(&right.name)
                .then_with(|| right.shared.cmp(&left.shared))
                .then_with(|| left.locations.cmp(&right.locations))
        });
        (skills, self.skipped)
    }
}

struct SkillTree {
    skill: AdoptedSkill,
    dirs: BTreeMap<PathBuf, u32>,
    file_modes: BTreeMap<PathBuf, u32>,
    sources: BTreeSet<PathBuf>,
    remaining_bytes: u64,
    nested_link: bool,
    check_destination_access: bool,
    credential_files: BTreeSet<PathBuf>,
}

impl SkillTree {
    fn read(home: &Home, node: &Node, name: &str, check_destination_access: bool) -> Result<Self> {
        let mut tree = Self {
            skill: AdoptedSkill {
                name: name.to_owned(),
                shared: false,
                targets: BTreeSet::new(),
                locations: BTreeMap::new(),
                files: BTreeMap::new(),
                upstream: None,
            },
            dirs: BTreeMap::new(),
            file_modes: BTreeMap::new(),
            sources: BTreeSet::new(),
            remaining_bytes: MAX_ADOPTED_SKILL_BYTES,
            nested_link: false,
            check_destination_access,
            credential_files: BTreeSet::new(),
        };
        tree.visit(home, &node.path, node, Path::new(""), &mut BTreeSet::new())?;
        if let Some(bytes) = tree.skill.files.get(Path::new("scripts/resolve-space.sh")) {
            if shipped_bundle_resolver(
                Path::new("scripts/resolve-space.sh"),
                bytes,
                tree.skill
                    .files
                    .get(Path::new(".wenlan-managed"))
                    .map(Vec::as_slice),
            ) {
                tree.credential_files
                    .remove(Path::new("scripts/resolve-space.sh"));
            }
        }
        if tree.credential_files.is_empty() {
            let entry = tree
                .skill
                .files
                .get(Path::new("SKILL.md"))
                .context("missing regular SKILL.md")?;
            std::str::from_utf8(entry).context("SKILL.md is not readable UTF-8")?;
        }
        Ok(tree)
    }

    fn link(&self, node: &Node) -> AdoptionLink {
        AdoptionLink {
            resolved: ResolvedLink::Skill {
                mode: permission_mode(&node.metadata),
                directories: self.dirs.clone(),
                files: self
                    .skill
                    .files
                    .iter()
                    .map(|(path, bytes)| {
                        (
                            path.clone(),
                            ResolvedFile::new(bytes, self.file_modes[path]),
                        )
                    })
                    .collect(),
            },
            symlink_hops: node.symlink_hops,
        }
    }

    fn visit(
        &mut self,
        home: &Home,
        root: &Path,
        node: &Node,
        within: &Path,
        parents: &mut BTreeSet<PathBuf>,
    ) -> Result<()> {
        ensure!(
            within.components().count() <= MAX_ADOPTED_SKILL_DEPTH,
            "skill assets are too deeply nested (limit {MAX_ADOPTED_SKILL_DEPTH})"
        );
        ensure!(
            parents.insert(node.path.clone()),
            "skill symlink cycle at {}",
            node.path.display()
        );
        #[cfg(windows)]
        if self.check_destination_access {
            home.windows_tool_directory(&node.path)
                .with_context(|| format!("check permissions on {}", node.path.display()))?
                .context("skill directory disappeared")?;
        }
        for name in home.names(node)? {
            let name = name
                .to_str()
                .context("skill has a file name that is not UTF-8")?;
            if skip_skill_asset(name) {
                continue;
            }
            ensure!(
                self.skill.files.len() + self.dirs.len()
                    + self.credential_files.iter().filter(|path| !self.skill.files.contains_key(*path)).count()
                    < MAX_ADOPTED_SKILL_ENTRIES,
                "skill exceeds the {MAX_ADOPTED_SKILL_ENTRIES} files and directories allowed for import"
            );
            let source = node.path.join(name);
            let entry = home.resolve(&source)?.with_context(|| {
                format!("{} disappeared during skill discovery", source.display())
            })?;
            self.nested_link |= entry.symlink_hops != 0;
            ensure!(
                entry.path.starts_with(root),
                "{} points outside its skill folder",
                source.display()
            );
            self.sources.extend([source, entry.path.clone()]);
            let relative = within.join(name);
            if entry.metadata.is_dir() {
                self.dirs
                    .insert(relative.clone(), permission_mode(&entry.metadata));
                self.visit(home, root, &entry, &relative, parents)?;
            } else {
                let (bytes, mode) = home.read_file(
                    &entry,
                    self.remaining_bytes,
                    &format!(
                        "the {} MiB total import limit for a skill",
                        MAX_ADOPTED_SKILL_BYTES / (1024 * 1024)
                    ),
                    self.check_destination_access,
                )?;
                self.remaining_bytes -= bytes.len() as u64;
                if contains_credential_bytes(&bytes) {
                    self.credential_files.insert(relative.clone());
                    if relative == Path::new("scripts/resolve-space.sh") {
                        self.file_modes.insert(relative.clone(), mode);
                        self.skill.files.insert(relative, bytes);
                    }
                } else {
                    self.file_modes.insert(relative.clone(), mode);
                    self.skill.files.insert(relative, bytes);
                }
            }
        }
        parents.remove(&node.path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    /// A file with a line of its own is the person's, however many shared
    /// rules it also holds: its `@` line stays, so the tool keeps reading it.
    #[test]
    fn a_file_with_a_line_of_its_own_is_not_the_shared_rules() {
        let shared = "# Shared\n\n- Use pnpm.\n- Never force-push.\n";
        assert!(!super::holds_most_shared_lines(
            &format!("{shared}- One more.\n"),
            shared
        ));
        let mut notes = String::from("# Notes\n\n- Use pnpm.\n");
        for at in 0..200 {
            notes.push_str(&format!("- Note {at}.\n"));
        }
        assert!(!super::holds_most_shared_lines(&notes, shared));
    }

    /// A file whose rule lines are all shared rules, at least half of them,
    /// is the shared rules. Headings, fences and horizontal rules don't count.
    #[test]
    fn a_file_of_only_shared_rules_is_the_shared_rules() {
        let shared = "# Shared\n\n- Use pnpm.\n- Never force-push.\n- Small pull requests.\n";
        assert!(super::holds_most_shared_lines(shared, shared));
        assert!(super::holds_most_shared_lines(
            "# My rules\n\n---\n```\n- Use pnpm.\n```\n- Never force-push.\n",
            shared
        ));
        assert!(!super::holds_most_shared_lines("- Use pnpm.\n", shared));
        assert!(!super::holds_most_shared_lines(
            "# Only a heading\n",
            shared
        ));
        assert!(!super::holds_most_shared_lines(shared, ""));
        assert!(!super::holds_most_shared_lines("", "# Only a heading\n"));
    }

    #[test]
    fn a_hash_line_that_is_not_a_heading_is_a_line_of_its_own() {
        let shared = "- Use pnpm.\n- Never force-push.\n";
        for own in [
            "#1 rule: never deploy on Friday\n",
            "```\n# never deploy on Friday\n```\n",
        ] {
            assert!(
                !super::holds_most_shared_lines(&format!("{shared}{own}"), shared),
                "{own:?}"
            );
        }
    }

    use super::*;
    use std::fs;

    #[cfg(unix)]
    #[test]
    fn rulesync_preview_counts_a_new_skill_copy_once_per_folder() {
        let home = tempfile::tempdir().unwrap();
        for (path, text) in [
            (".claude/CLAUDE.md", "Rule.\n"),
            (
                ".agents/skills/demo/SKILL.md",
                "---\nname: demo\ndescription: Demo.\n---\nBody.\n",
            ),
            (".agents/skills/demo/notes.md", "One.\n"),
            (".agents/skills/demo/refs/two.md", "Two.\n"),
        ] {
            let path = home.path().join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        fs::create_dir_all(home.path().join(".claude/skills")).unwrap();
        std::os::unix::fs::symlink(
            home.path().join(".agents/skills/demo"),
            home.path().join(".claude/skills/demo"),
        )
        .unwrap();
        let plan = crate::rulesync_personal::plan_adoption(home.path()).unwrap();
        assert_eq!(
            plan.new_files,
            vec![wenlan_types::rulesync::AdoptionNewFiles {
                tool: "Claude Code".into(),
                files: 1
            }]
        );
    }

    fn put(home: &Path, path: &str, bytes: impl AsRef<[u8]>) {
        let path = home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn target(tool: &str, rules: Option<&str>, skills: Option<&str>) -> AdoptionTarget {
        AdoptionTarget {
            tool: tool.into(),
            rules_path: rules.map(PathBuf::from),
            skills_path: skills.map(PathBuf::from),
        }
    }

    #[test]
    fn rulesync_adopt_old_owned_resolver_only() {
        let home = tempfile::tempdir().unwrap();
        let folder = ".agents/skills/wenlan";
        put(
            home.path(),
            &format!("{folder}/SKILL.md"),
            "---\nname: wenlan\ndescription: Wenlan skill\n---\n",
        );
        put(
            home.path(),
            &format!("{folder}/.wenlan-managed"),
            "0123456789abcdef\n",
        );
        let old = include_bytes!("old_resolve_space_fixture.sh");
        put(
            home.path(),
            &format!("{folder}/scripts/resolve-space.sh"),
            old,
        );
        let scan =
            || discover(home.path(), &[target("test", None, Some(".agents/skills"))]).unwrap();
        let adopted = scan();
        assert!(adopted.skills.iter().any(|skill| skill.name == "wenlan"));
        put(
            home.path(),
            &format!("{folder}/scripts/resolve-space.sh"),
            [old.as_slice(), b"\napi-key: secret-token-value\n"].concat(),
        );
        let refused = scan();
        assert!(refused.skipped.keys().any(|path| path.ends_with("wenlan")));
    }

    #[test]
    fn rulesync_adoption_imports_claude_source_at_arbitrary_path() {
        let home = tempfile::tempdir().unwrap();
        let path = ".claude/CLAUDE.md";
        let shared = "Keep a record of decisions.\n";
        let overlay = "Use Claude's planning mode.\n";
        put(home.path(), "notes/my-rules.md", shared);
        put(
            home.path(),
            path,
            format!("@~/notes/my-rules.md\n{overlay}"),
        );

        let adoption = discover(home.path(), &[target("claudecode", Some(path), None)]).unwrap();
        assert_eq!(adoption.shared, shared);
        assert_eq!(adoption.overlays["claudecode"], overlay);
        assert_eq!(
            adoption.files[Path::new(path)].after,
            AdoptionEntry::File(format!("{shared}{overlay}").into_bytes())
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_linked_skill_approval_rejects_a_new_key() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let path = Path::new(".claude/skills/demo");
        put(home, "demo/SKILL.md", "Clean skill.");
        fs::create_dir_all(home.join(path.parent().unwrap())).unwrap();
        std::os::unix::fs::symlink(home.join("demo"), home.join(path)).unwrap();
        let adoption =
            discover(home, &[target("claudecode", None, Some(".claude/skills"))]).unwrap();
        let link = &adoption.links[path];
        assert!(link.matches(home, path).unwrap());
        put(
            home,
            "demo/token.txt",
            "api-key: w79wxza928af410e9c4f36xdpycb01h6",
        );
        assert!(!link.matches(home, path).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn windows_leaves_linked_rule_and_skill_replacements_unmanaged() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        put(home, "source/rules.md", "Tool rule\n");
        put(home, "source/skill/SKILL.md", "Skill content\n");
        link(home, ".claude/AGENTS.md", home.join("source/rules.md"));
        link(home, ".claude/skills/linked", home.join("source/skill"));

        let adoption = discover_with_platform(
            home,
            &[target(
                "claudecode",
                Some(".claude/AGENTS.md"),
                Some(".claude/skills"),
            )],
            None,
            true,
        )
        .unwrap();

        assert_eq!(
            adoption.skipped_rules[Path::new(".claude/AGENTS.md")].code,
            Code::LinkedRule
        );
        assert_eq!(
            adoption.skipped[Path::new(".claude/skills/linked")].code,
            Code::LinkedSkill
        );
        assert!(!adoption.files.contains_key(Path::new(".claude/AGENTS.md")));
        assert!(!adoption
            .files
            .contains_key(Path::new(".claude/skills/linked")));
        assert!(!adoption.links.contains_key(Path::new(".claude/AGENTS.md")));
        assert!(!adoption
            .links
            .contains_key(Path::new(".claude/skills/linked")));
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1d_checks_link_assets_again_before_detaching() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        put(home, "source/skill/SKILL.md", "Skill content\n");
        put(home, "source/skill/guide.txt", "Same contents\n");
        put(home, "source/skill/alias.txt", "Same contents\n");
        let destination = Path::new(".claude/skills/example");
        link(home, ".claude/skills/example", home.join("source/skill"));
        let adoption =
            discover(home, &[target("claudecode", None, Some(".claude/skills"))]).unwrap();
        let expected = &adoption.links[destination];
        assert!(expected.matches(home, destination).unwrap());

        fs::remove_file(home.join("source/skill/alias.txt")).unwrap();
        link(home, "source/skill/alias.txt", Path::new("guide.txt"));
        assert!(!expected.matches(home, destination).unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_step1d_windows_link_skip_still_enrolls_the_tool() {
        use crate::rulesync_personal::{additional_targets, PersonalMaster};

        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        put(home, "source/rules.md", "Tool rule\n");
        link(home, ".claude/CLAUDE.md", home.join("source/rules.md"));
        put(home, ".claude/skills/example/SKILL.md", "Skill content\n");
        let adoption = discover_with_platform(
            home,
            &[target(
                "claudecode",
                Some(".claude/CLAUDE.md"),
                Some(".claude/skills"),
            )],
            None,
            true,
        )
        .unwrap();
        assert!(adoption
            .skipped_rules
            .contains_key(Path::new(".claude/CLAUDE.md")));
        assert!(adoption
            .files
            .contains_key(Path::new(".claude/skills/example/SKILL.md")));
        let mut master = PersonalMaster::new(&adoption);
        assert!(
            master.overlays.contains_key("claudecode"),
            "the tool must stay enrolled for pull-back"
        );
        assert!(additional_targets(home, &master).unwrap().is_empty());

        // Older journals already tracked the adopted skills even when the
        // linked rule left no overlay entry for this tool.
        master.overlays.remove("claudecode");
        assert!(master.enrolls_target("claudecode"));
        assert!(additional_targets(home, &master).unwrap().is_empty());
    }

    #[test]
    fn symlink_replacement_policy_is_platform_independent() {
        assert!(!symlink_replacement_supported(true));
        assert!(symlink_replacement_supported(false));
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_windows_leaves_linked_personal_files_unmanaged() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        put(home, "source/check.md", "Check.\n");
        let path = Path::new(".claude/commands/check.md");
        link(home, path.to_str().unwrap(), "../../source/check.md");

        let windows =
            discover_personal_files_with_platform(home, ["claudecode"], &BTreeSet::new(), true)
                .unwrap();
        assert!(windows.skipped[path]
            .reason
            .contains("Windows cannot replace"));
        assert!(!windows.files.contains_key(path));
        assert!(!windows.links.contains_key(path));

        let unix =
            discover_personal_files_with_platform(home, ["claudecode"], &BTreeSet::new(), false)
                .unwrap();
        assert!(unix.files.contains_key(path));
        assert!(unix.links.contains_key(path));
    }

    #[test]
    fn rulesync_windows_leaves_read_only_personal_files_unmanaged() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let path = Path::new(".claude/commands/check.md");
        put(home, path.to_str().unwrap(), "Check.\n");
        let absolute = home.join(path);
        let mut permissions = std::fs::metadata(&absolute).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&absolute, permissions).unwrap();
        let windows =
            discover_personal_files_with_platform(home, ["claudecode"], &BTreeSet::new(), true)
                .unwrap();
        assert!(windows.skipped[path].reason.contains("read-only"));
        assert!(!windows.files.contains_key(path));
    }

    #[cfg(unix)]
    #[test]
    fn adoption_omits_nested_tool_private_skill_state() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        for file in [
            "SKILL.md",
            "agents/openai.yaml",
            ".claude/.cc-writes",
            "scripts/.claude/.cc-writes/log",
        ] {
            put(home, &format!("src/own/{file}"), "skill content\n");
        }
        link(home, ".codex/skills/own", home.join("src/own"));

        let adoption = discover(home, &[target("codexcli", None, Some(".codex/skills"))]).unwrap();
        assert_eq!(
            adoption.skills[0].files.keys().collect::<Vec<_>>(),
            [Path::new("SKILL.md"), Path::new("agents/openai.yaml")]
        );
        assert!(adoption
            .files
            .keys()
            .all(|path| !path.starts_with(".codex/skills/own/.claude")
                && !path.starts_with(".codex/skills/own/scripts/.claude")));
    }

    #[cfg(unix)]
    fn link(home: &Path, path: &str, target: impl AsRef<Path>) {
        let path = home.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn adopted_skills_keep_verified_installer_sources_and_plain_copies() {
        use crate::rulesync_personal::{adoption_plan, PersonalMaster};
        use wenlan_types::rulesync::AdoptionSkillOutcome;

        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let git = |path: &str, args: &[&str]| {
            let result = std::process::Command::new("git")
                .arg("-C")
                .arg(home.join(path))
                .args([
                    "-c",
                    "core.hooksPath=/dev/null",
                    "-c",
                    "commit.gpgsign=false",
                ])
                .args(args)
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap().trim().to_string()
        };
        put(home, ".agents/skills/locked/SKILL.md", "Locked skill\n");
        put(home, ".agents/skills/checked-out/SKILL.md", "Git skill\n");
        put(home, ".agents/local/handmade/SKILL.md", "Plain skill\n");
        put(home, ".agents/.skill-lock.json", br#"{"skills":{"locked":{
            "sourceType":"github","source":"another/project","sourceUrl":"https://github.com/another/project.git",
            "skillPath":"library/locked/SKILL.md","skillFolderHash":"0123456789abcdef0123456789abcdef01234567"
        }}}"#);
        git(".agents", &["init", "-q"]);
        git(
            ".agents",
            &[
                "remote",
                "add",
                "origin",
                "git@github.com:owner/harness.git",
            ],
        );
        git(".agents", &["add", "--", "skills"]);
        git(
            ".agents",
            &[
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.test",
                "commit",
                "-qm",
                "skills",
            ],
        );
        let revision = git(".agents", &["rev-parse", "HEAD"]);
        git(".agents/local/handmade", &["init", "-q"]);
        put(home, ".agents/skills/staged/SKILL.md", "A local addition\n");
        git(".agents", &["add", "--", "skills/staged"]);

        put(
            home,
            "install/node_modules/acpx/skills/acpx/SKILL.md",
            "Package skill\n",
        );
        put(
            home,
            "install/node_modules/acpx/package.json",
            br#"{"name":"acpx","version":"0.14.0"}"#,
        );
        put(
            home,
            "install/package-lock.json",
            br#"{"packages":{"node_modules/acpx":{
            "version":"0.14.0","resolved":"https://registry.npmjs.org/acpx/-/acpx-0.14.0.tgz"
        }}}"#,
        );
        link(
            home,
            ".claude/skills/alias",
            home.join(".agents/skills/locked"),
        );
        for (name, source) in [
            ("checked-out", ".agents/skills/checked-out"),
            ("plain", ".agents/local/handmade"),
            ("acpx", "install/node_modules/acpx/skills/acpx"),
        ] {
            link(home, &format!(".codex/skills/{name}"), home.join(source));
        }

        let adoption = discover(
            home,
            &[
                target("claudecode", None, Some(".claude/skills")),
                target("codexcli", None, Some(".codex/skills")),
            ],
        )
        .unwrap();
        let loaded: PersonalMaster =
            serde_json::from_slice(&serde_json::to_vec(&PersonalMaster::new(&adoption)).unwrap())
                .unwrap();
        let sources = loaded
            .skills
            .into_iter()
            .map(|skill| (skill.name, skill.upstream))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            sources["checked-out"],
            Some(SkillUpstream::GitHub {
                repository: "owner/harness".into(),
                directory: "skills/checked-out".into(),
                revision: Some(revision),
                checkout: Some(".agents".into()),
            })
        );
        assert_eq!(
            sources["locked"],
            Some(SkillUpstream::GitHub {
                repository: "another/project".into(),
                directory: "library/locked".into(),
                revision: None,
                checkout: None,
            })
        );
        assert_eq!(
            sources["acpx"],
            Some(SkillUpstream::Npm {
                package: "acpx".into(),
                version: "0.14.0".into(),
                directory: "skills/acpx".into(),
            })
        );
        assert_eq!(sources["plain"], None);
        assert_eq!(sources["staged"], None);
        let outcomes = adoption_plan(&adoption)
            .unwrap()
            .skills
            .into_iter()
            .map(|skill| (skill.path, skill.outcome))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(
            outcomes[".claude/skills/alias"],
            AdoptionSkillOutcome::TrackedUpstream {
                upstream: sources["locked"].clone().unwrap(),
            }
        );
        assert_eq!(
            outcomes[".codex/skills/plain"],
            AdoptionSkillOutcome::PlainCopy
        );
        assert!(home.join(".claude/skills/alias").is_symlink());
        assert_eq!(
            outcomes[".codex/skills/checked-out"],
            AdoptionSkillOutcome::TrackedUpstream {
                upstream: sources["checked-out"].clone().unwrap(),
            }
        );
        assert!(matches!(
            outcomes[".agents/skills/checked-out"],
            AdoptionSkillOutcome::Skipped { .. }
        ));
    }

    #[test]
    fn claude_import_chain_imports_the_source_and_keeps_wrapper_lines() {
        let home = tempfile::tempdir().unwrap();
        let path = ".claude/CLAUDE.md";
        let shared = "Shared\nRepeated\nMiddle\nRepeated\n";
        let overlay =
            "Claude adapter line.\nClaude own line.\nRepeated\n```md\n@./literal.md\n```\n";
        let actual =
            "@~/layouts/claude.md\nClaude own line.\nRepeated\n```md\n@./literal.md\n```\n";
        put(home.path(), "layouts/common.md", shared);
        put(
            home.path(),
            "layouts/claude.md",
            "@./common.md\nClaude adapter line.\n",
        );
        put(home.path(), path, actual);
        let adoption = discover(home.path(), &[target("claudecode", Some(path), None)]).unwrap();
        assert_eq!(adoption.shared, shared);
        assert_eq!(adoption.overlays["claudecode"], overlay);
        assert_eq!(adoption.files.len(), 1);
        assert_eq!(
            adoption.files[Path::new(path)].after,
            AdoptionEntry::File(format!("{shared}{overlay}").into_bytes())
        );
        assert_eq!(fs::read_to_string(home.path().join(path)).unwrap(), actual);
    }

    #[test]
    fn rulesync_checkout_anchors_relative_native_claude_imports() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), ".claude/my-rules.md", "Native guidance.");
        let local = "@./my-rules.md\n@~/existing.md\n```markdown\n@./example.md\n```\n";
        let shared = "@./shared.md\n";
        assert_eq!(
            checkout_claude_imports(home.path(), local, &format!("{shared}{local}")).unwrap(),
            format!(
                "{shared}{}",
                local.replace("@./my-rules.md", "@~/.claude/./my-rules.md")
            )
        );
    }

    #[test]
    fn rulesync_checkout_anchors_a_resolved_extensionless_import() {
        let home = tempfile::tempdir().unwrap();
        put(home.path(), ".claude/RULES", "Native guidance.");
        let native = "@RULES\n@someone\n";
        let source = format!("@somebody\n{native}");
        assert_eq!(
            checkout_claude_imports(home.path(), native, &source).unwrap(),
            "@somebody\n@~/.claude/RULES\n@someone\n"
        );
    }

    /// UX-SKILL-SHARE-2: a skill Wenlan placed for a team is the team's,
    /// never brought in as the person's own; theirs beside it still is.
    #[test]
    fn bring_in_leaves_out_a_team_skill_wenlan_placed() {
        let home = tempfile::tempdir().unwrap();
        for name in ["ship", "review"] {
            put(
                home.path(),
                &format!(".claude/skills/{name}/SKILL.md"),
                format!("---\nname: {name}\ndescription: A step\n---\nDo it.\n"),
            );
        }
        let adoption = discover_with_shared(
            home.path(),
            &[target(
                "claudecode",
                Some(".claude/CLAUDE.md"),
                Some(".claude/skills"),
            )],
            "Shared.\n",
            &BTreeSet::new(),
            &BTreeSet::from([PathBuf::from(".claude/skills/ship")]),
        )
        .unwrap();
        let names: Vec<&str> = adoption
            .skills
            .iter()
            .map(|skill| skill.name.as_str())
            .collect();
        assert_eq!(names, ["review"]);
        assert!(!adoption
            .files
            .keys()
            .any(|path| path.starts_with(".claude/skills/ship")));
        assert!(!adoption.skipped.keys().any(|path| path.ends_with("ship")));
    }

    #[test]
    fn additional_tool_uses_saved_shared_rules_without_reading_an_import() {
        let home = tempfile::tempdir().unwrap();
        let shared = "Originally adopted.\n";
        fs::create_dir(home.path().join("source.md")).unwrap();
        put(
            home.path(),
            ".claude/CLAUDE.md",
            "@~/source.md\nClaude overlay.\n",
        );
        let adoption = discover_with_shared(
            home.path(),
            &[target("claudecode", Some(".claude/CLAUDE.md"), None)],
            shared,
            &BTreeSet::new(),
            &BTreeSet::new(),
        )
        .unwrap();
        assert_eq!(adoption.shared, shared);
        assert!(!adoption.sources.contains(Path::new("source.md")));
    }

    #[test]
    fn kept_own_lines_drop_a_spacing_edit_and_the_shared_layout() {
        let shared = "# Shared\n\nOne rule.\nSecond rule.\n";
        let tool = "# Shared\n\nOne  rule.\n\n\nClaude only.\n";
        assert_eq!(without_shared_kept(shared, tool), "Claude only.\n");
        // The strict form used everywhere else is unchanged.
        assert_eq!(
            without_shared(shared, tool),
            "\nOne  rule.\n\n\nClaude only.\n"
        );
    }

    #[test]
    fn kept_own_lines_keep_a_nested_line_with_its_indent() {
        let shared = "- Run tests\n";
        let tool = "## Mine\n  - Run tests\n- Run tests\n";
        assert_eq!(
            without_shared_kept(shared, tool),
            "## Mine\n  - Run tests\n"
        );
    }

    #[test]
    fn kept_own_lines_take_the_older_how_i_work_heading_as_wenlans() {
        let generated = "\n## My rules\n\n- Page rule.\n";
        let own = "Claude only.\n\n## How I work\n\n- Page rule.\n- Mine under it.\n";
        assert_eq!(
            kept_own_lines(generated, own),
            "Claude only.\n\n- Mine under it.\n"
        );
        // The older heading at another level is the person's own.
        let own = "Claude only.\n\n# How I work\n\n- Mine.\n";
        assert_eq!(kept_own_lines(generated, own), own);
    }

    #[test]
    fn kept_own_lines_keep_a_heading_with_only_the_persons_lines_under_it() {
        let generated = "\n## My rules\n\n- Page rule.\n\n## Read when needed\n\n- Notes: @x.md\n";
        for own in [
            "Claude only.\n\n## How I work\n\n- I pair on Fridays.\n",
            "Claude only.\n\n## My rules\n\n- I pair on Fridays.\n",
            "Claude only.\n\n## Read when needed\n\n- My notes.\n",
        ] {
            assert_eq!(kept_own_lines(generated, own), own);
        }
        // Their own section stays even after Wenlan's part.
        assert_eq!(
            kept_own_lines(
                generated,
                "Mine.\n\n## My rules\n\n- Page rule.\n\n## How I work\n\n- I pair.\n"
            ),
            "Mine.\n\n## How I work\n\n- I pair.\n"
        );
    }

    #[test]
    fn shared_rules_are_held_only_as_whole_lines() {
        assert!(holds_lines("Mine.\nUse tabs.\nMore.\n", "Use tabs.\n"));
        assert!(holds_lines("Use tabs.\r\n", "Use tabs.\n"));
        assert!(!holds_lines("Never use tabs.\n", "use tabs.\n"));
        assert!(!holds_lines("Use tabs. Always.\n", "Use tabs.\n"));
        assert!(!holds_lines("Mine.\n", "\n"));
    }

    #[test]
    fn kept_own_lines_keep_the_persons_heading_after_a_stale_part() {
        let generated = "\n## My rules\n\n- A.\n- New.\n\n## Read when needed\n\n- Notes: @x.md\n";
        let own = "Mine.\n\n## My rules\n\n- A.\n\n## Read when needed\n\n- My notes.\n";
        assert_eq!(
            kept_own_lines(generated, own),
            "Mine.\n\n## Read when needed\n\n- My notes.\n"
        );
    }

    #[test]
    fn kept_own_lines_leave_out_the_written_part_only_where_it_is_anchored() {
        let generated = "\n## My rules\n\n- Page rule.\n";
        // Copied as one block.
        let own = "Claude only.\n\n\n## My rules\n\n- Page rule.\n- Claude mine.\n";
        assert_eq!(
            kept_own_lines(generated, own),
            "Claude only.\n\n- Claude mine.\n"
        );
        // A page rule changed since the file was kept: the part goes from
        // its heading on. The person's line above it that reads like a page
        // rule stays, and so does the old page rule, which Wenlan cannot tell
        // from a line of the person's own.
        let generated = "\n## My rules\n\n- Page rule.\n- New page rule.\n";
        let own = "- Page rule.\n\n## My rules\n\n- Old page rule.\n- Page rule.\n";
        assert_eq!(
            kept_own_lines(generated, own),
            "- Page rule.\n\n- Old page rule.\n"
        );
        // Lines above the heading that read like page rules are the
        // person's, however many match.
        let generated = "\n## My rules\n\n- A.\n- B.\n- New.\n";
        let own = "- A.\n- B.\n\n## My rules\n\n- A.\n- Old.\n";
        assert_eq!(kept_own_lines(generated, own), "- A.\n- B.\n\n- Old.\n");
        // With no page rule under it, the heading is the person's.
        let own = "- A.\n- B.\n\n## My rules\n\n- Old.\n";
        assert_eq!(kept_own_lines(generated, own), own);
        let generated = "\n## My rules\n\n- Page rule.\n- New page rule.\n";
        // None of its headings: nothing is taken out.
        let own = "- Page rule.\n- Mine.\n";
        assert_eq!(kept_own_lines(generated, own), own);
        // The person's own heading stays.
        let own = "## Mine\n\n- Mine too.\n";
        assert_eq!(kept_own_lines(generated, own), own);
        assert_eq!(kept_own_lines("", own), own);
    }

    #[test]
    fn kept_own_lines_read_a_hash_line_in_a_code_block_as_a_line() {
        let generated = "\n## My rules\n\n- Page rule.\n";
        let own = "Mine.\n\n## My rules\n\n```sh\n# install\n```\n- Page rule.\n";
        let kept = kept_own_lines(generated, own);
        assert_eq!(kept.matches("## My rules").count(), 0, "{kept}");
        assert_eq!(kept.matches("- Page rule.").count(), 0, "{kept}");
        assert!(kept.contains("```sh\n# install\n```\n"), "{kept}");
    }

    fn rule_input<'a>(tool: &'a str, body: &str, sources: &[(&str, &str)]) -> RuleInput<'a> {
        RuleInput {
            tool,
            path: Path::new(tool),
            file: None,
            body: body.to_owned(),
            sources: sources
                .iter()
                .map(|(path, text)| (PathBuf::from(path), (*text).to_owned()))
                .collect(),
            generated: false,
            skip: None,
            imported: BTreeMap::new(),
        }
    }

    #[test]
    fn shared_source_is_none_when_it_is_not_one_file() {
        let (one, two) = (PathBuf::from("one.md"), PathBuf::from("two.md"));
        let (first, second) = ("- First.\n".to_owned(), "- Second.\n".to_owned());
        let candidates = || BTreeMap::from([(&one, &first), (&two, &second)]);
        // Both qualify: each is loaded by two tools.
        let both = [
            rule_input(
                "a",
                "",
                &[("one.md", "- First.\n"), ("two.md", "- Second.\n")],
            ),
            rule_input(
                "b",
                "",
                &[("one.md", "- First.\n"), ("two.md", "- Second.\n")],
            ),
        ];
        assert_eq!(shared_candidate(&candidates(), &both), None);
        // Neither qualifies: each is loaded by one tool and held by no other.
        let neither = [
            rule_input("a", "", &[("one.md", "- First.\n")]),
            rule_input("b", "- Other.\n", &[("two.md", "- Second.\n")]),
        ];
        assert_eq!(shared_candidate(&candidates(), &neither), None);
    }

    #[test]
    fn kept_own_lines_take_out_the_shared_block_where_it_was_copied_whole() {
        let shared = "- X\n- Y\n";
        let tool = "- X\n# Mine\n- Y\n- X\n- Y\n";
        assert_eq!(without_shared_kept(shared, tool), "- X\n# Mine\n- Y\n");
        // A spacing edit inside the copied block still matches it.
        let spaced = "- X\n# Mine\n- Y\n\n-  X\n- Y\n";
        assert_eq!(without_shared_kept(shared, spaced), "- X\n# Mine\n- Y\n");
    }

    #[test]
    fn kept_own_lines_keep_one_blank_line_where_shared_text_was() {
        let tool = "Own A\n\nShared 1\n\nOwn B\n";
        assert_eq!(without_shared_kept("Shared 1\n", tool), "Own A\n\nOwn B\n");
        let crlf = "Own A\r\n\r\nShared  1\r\n\r\n\r\nOwn B\r\n\r\nOwn C\r\n";
        assert_eq!(
            without_shared_kept("Shared 1\n", crlf),
            "Own A\r\n\r\nOwn B\r\n\r\nOwn C\r\n"
        );
    }

    #[test]
    fn shared_occurrences_and_overlay_variants_preserve_intentional_repeats() {
        let shared = "repeat\nanchor\nrepeat\nlast\n";
        let tool = "repeat\r\nhand edit\r\nanchor\r\nrepeat\r\nlast\r\nrepeat\r\n";
        assert_eq!(without_shared(shared, tool), "hand edit\r\nrepeat\r\n");
        let adapter = "header\nfrom adapter\nreuse\nreuse\n";
        let current = "opening note\nheader\nreuse\nfrom tool\nreuse\nreuse\n";
        assert_eq!(
            merge_variants(adapter, current),
            "opening note\nheader\nfrom adapter\nreuse\nfrom tool\nreuse\nreuse\n"
        );
        assert_eq!(
            merge_variants("first\nsecond\n", "second\nfirst\n"),
            "second\nfirst\n"
        );
    }

    #[cfg(unix)]
    #[test]
    fn rulesync_adoption_imports_codex_symlink_at_arbitrary_path() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let shared = "# Shared\n\ncommon\n";
        let link_path = ".codex/AGENTS.md";
        let resolved = "notes/my-rules.md";
        let raw_link = Path::new("../notes/my-rules.md");
        put(home, resolved, shared);
        link(home, link_path, raw_link);

        let adoption = discover(home, &[target("codexcli", Some(link_path), None)]).unwrap();
        assert_eq!(adoption.shared, shared);
        assert_eq!(adoption.overlays["codexcli"], "");
        assert_eq!(
            adoption.files[Path::new(link_path)],
            AdoptionFile {
                before: AdoptionEntry::Symlink {
                    target: raw_link.to_path_buf(),
                    bytes: Some(shared.as_bytes().to_vec())
                },
                after: AdoptionEntry::File(shared.as_bytes().to_vec()),
            }
        );
        assert!(adoption.sources.contains(Path::new(resolved)));
        assert_eq!(fs::read_link(home.join(link_path)).unwrap(), raw_link);
    }

    #[test]
    fn claude_examples_and_explicit_configuration_imports_are_handled_safely() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let target = target("claudecode", Some(".claude/CLAUDE.md"), None);
        let literal =
            "    @./indented-example.md\n\n<!--\n@./comment-example.md\n-->\n\n@somebody\n";
        put(home, ".claude/CLAUDE.md", literal);
        let adoption = discover(home, std::slice::from_ref(&target)).unwrap();
        assert_eq!(adoption.overlays["claudecode"], literal);
        put(home, ".claude/settings.json", "excluded\n");
        put(home, ".claude/CLAUDE.md", "@./settings.json\n");
        assert!(discover(home, &[target])
            .unwrap_err()
            .to_string()
            .contains("tool configuration file"));
    }

    fn rejected_config_import(home: &Path, imported: &str) -> bool {
        put(home, ".claude/CLAUDE.md", format!("@~/{imported}\n"));
        let targets = [target("claudecode", Some(".claude/CLAUDE.md"), None)];
        let Err(error) = discover(home, &targets) else {
            return false;
        };
        let message = format!("{error:#}");
        assert!(message.contains("tool configuration file"), "{message}");
        assert!(!message.contains("DUMMY_CREDENTIAL"), "{message}");
        true
    }

    #[test]
    fn claude_rule_import_rejects_configuration_names_case_insensitively() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let mut admitted = Vec::new();
        let json = r#"{"profile":"DUMMY_CREDENTIAL"}"#;
        for (path, content) in [
            (".claude.json", json),
            ("parts/SETTINGS.JsOn", json),
            (".CoDeX/nested/SeTtInGs.LoCaL.JsOn", json),
            ("parts/SeTtInGs.Managed.JsOn", json),
            (
                ".cLaUdE/nested/CoNfIg.ToMl",
                "profile = 'DUMMY_CREDENTIAL'\n",
            ),
            (".CoDeX/HoOkS/script.md", "DUMMY_CREDENTIAL\n"),
        ] {
            put(home, path, content);
            if !rejected_config_import(home, path) {
                admitted.push(path);
            }
        }
        assert!(admitted.is_empty(), "admitted configuration: {admitted:?}");
    }

    #[test]
    fn claude_rule_import_rejects_configuration_keys_in_json_and_toml() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let mut admitted = Vec::new();
        for (path, content) in [
            (
                "parts/servers.JsOn",
                r#"{"mCpSeRvErS":{"test":"DUMMY_CREDENTIAL"}}"#,
            ),
            (
                "parts/variables.json",
                r#"{"profiles":[{"EnV":{"TOKEN":"DUMMY_CREDENTIAL"}}]}"#,
            ),
            (
                "parts/commands.ToMl",
                "[HoOkS]\ncommand = 'DUMMY_CREDENTIAL'\n",
            ),
            (
                "parts/variables.toml",
                "[[profiles]]\nEnV.TOKEN = 'DUMMY_CREDENTIAL'\n",
            ),
            (
                "parts/codex-servers.toml",
                "[mcp_servers.test]\nurl = 'DUMMY_CREDENTIAL'\n",
            ),
            (
                "parts/duplicate.json",
                r#"{"profile":{"env":{"TOKEN":"DUMMY_CREDENTIAL"}},"profile":{}}"#,
            ),
            ("parts/partial.toml", "[env]\nTOKEN = 'DUMMY_CREDENTIAL\n"),
        ] {
            put(home, path, content);
            if !rejected_config_import(home, path) {
                admitted.push(path);
            }
        }
        assert!(admitted.is_empty(), "admitted configuration: {admitted:?}");
    }

    #[cfg(unix)]
    #[test]
    fn claude_rule_import_rejects_configuration_reached_through_links() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let json = r#"{"profile":"DUMMY_CREDENTIAL"}"#;
        put(home, ".claude.json", json);
        link(home, "parts/direct.md", "../.claude.json");
        put(home, "parts/renamed.md", json);
        link(home, "parts/SeTtInGs.JsOn", "renamed.md");
        link(home, "parts/chain.md", "SeTtInGs.JsOn");
        put(
            home,
            "parts/hidden.JsOn",
            r#"{"env":{"TOKEN":"DUMMY_CREDENTIAL"}}"#,
        );
        link(home, "parts/resolved.md", "hidden.JsOn");
        put(
            home,
            "parts/structured.md",
            r#"{"env":{"TOKEN":"DUMMY_CREDENTIAL"}}"#,
        );
        link(home, "parts/requested.JsOn", "structured.md");
        link(home, "parts/renamed-format.md", "requested.JsOn");

        let admitted: Vec<_> = [
            "parts/direct.md",
            "parts/chain.md",
            "parts/resolved.md",
            "parts/requested.JsOn",
            "parts/renamed-format.md",
        ]
        .into_iter()
        .filter(|path| !rejected_config_import(home, path))
        .collect();
        assert!(admitted.is_empty(), "admitted configuration: {admitted:?}");
    }

    #[test]
    fn claude_rule_import_keeps_json_and_toml_with_no_configuration_keys() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let json = "{\n// Terms used in sample rules.\n\"glossary\":[\"mcpServers\",\"hooks\",\"env\"],\n}\n";
        let toml = "glossary = ['mcpServers', 'hooks', 'env']\n";
        put(home, ".claude/CLAUDE.md", "@~/terms.JsOn\n@~/terms.ToMl\n");
        put(home, "terms.JsOn", json);
        put(home, "terms.ToMl", toml);
        let adoption = discover(
            home,
            &[target("claudecode", Some(".claude/CLAUDE.md"), None)],
        )
        .unwrap();
        assert!(adoption.shared.is_empty());
        assert_eq!(adoption.overlays["claudecode"], format!("{json}{toml}"));
    }

    #[test]
    fn claude_import_cycles_stop_discovery() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        put(home, ".claude/CLAUDE.md", "@./nested.md\n");
        put(home, ".claude/nested.md", "@./CLAUDE.md\n");
        let error = discover(
            home,
            &[target("claudecode", Some(".claude/CLAUDE.md"), None)],
        )
        .unwrap_err();
        assert!(error.to_string().contains("import cycle"));
    }

    #[cfg(unix)]
    #[test]
    fn skills_keep_per_tool_link_subsets_and_distinct_hand_installed_copies() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        put(home, ".agents/skills/common/SKILL.md", "shared content\n");
        put(
            home,
            ".agents/skills/common/assets/image.bin",
            [0, 0xff, 0xfe],
        );
        put(
            home,
            ".agents/skills/common/.git/config",
            "unrelated metadata\n",
        );
        fs::create_dir(home.join(".agents/skills/common/empty")).unwrap();
        put(home, ".agents/skills/unselected/SKILL.md", "no tool link\n");
        put(home, ".claude/skills/private/SKILL.md", "Claude copy\n");
        put(home, ".codex/skills/private/SKILL.md", "Codex copy\n");
        let raw_link = "../../.agents/skills/common";
        link(home, ".claude/skills/common", raw_link);
        let adoption = discover(
            home,
            &[
                target("claudecode", None, Some(".claude/skills")),
                target("codexcli", None, Some(".agents/skills")),
                target("codexcli", None, Some(".codex/skills")),
            ],
        )
        .unwrap();

        assert_eq!(adoption.skills.len(), 4);
        let shared = &adoption.skills[0];
        assert!(shared.shared);
        assert_eq!(
            shared.targets,
            BTreeSet::from(["claudecode".into(), "codexcli".into()])
        );
        assert_eq!(
            shared.locations["claudecode"],
            BTreeSet::from([PathBuf::from(".claude/skills/common")])
        );
        assert_eq!(shared.files[Path::new("assets/image.bin")], [0, 0xff, 0xfe]);
        assert!(!shared.files.contains_key(Path::new(".git/config")));
        for (tool, body) in [
            ("claudecode", "Claude copy\n"),
            ("codexcli", "Codex copy\n"),
        ] {
            let private = adoption
                .skills
                .iter()
                .find(|skill| skill.name == "private" && skill.targets.contains(tool))
                .unwrap();
            assert!(!private.shared);
            assert_eq!(private.targets.len(), 1);
            assert_eq!(private.files[Path::new("SKILL.md")], body.as_bytes());
        }
        assert_eq!(
            adoption.skills[3].targets,
            BTreeSet::from(["codexcli".into()])
        );
        assert_eq!(
            adoption.files[Path::new(".claude/skills/common")],
            AdoptionFile {
                before: AdoptionEntry::Symlink {
                    target: PathBuf::from(raw_link),
                    bytes: None
                },
                after: AdoptionEntry::Directory,
            }
        );
        assert_eq!(
            adoption.files[Path::new(".claude/skills/common/empty")].after,
            AdoptionEntry::Directory
        );
        assert_eq!(
            adoption.files[Path::new(".claude/skills/common/SKILL.md")],
            AdoptionFile {
                before: AdoptionEntry::Missing,
                after: AdoptionEntry::File(b"shared content\n".to_vec()),
            }
        );
        for (path, text) in [
            (".claude/skills/private/SKILL.md", "Claude copy\n"),
            (".codex/skills/private/SKILL.md", "Codex copy\n"),
        ] {
            let change = &adoption.files[Path::new(path)];
            assert_eq!(change.before, AdoptionEntry::File(text.as_bytes().to_vec()));
            assert_eq!(change.before, change.after);
        }
        assert!(adoption
            .files
            .contains_key(Path::new(".agents/skills/common/SKILL.md")));
        assert_eq!(
            fs::read_link(home.join(".claude/skills/common")).unwrap(),
            Path::new(raw_link)
        );
    }

    #[cfg(unix)]
    #[test]
    fn links_are_confined_to_the_supplied_home_and_skill_assets_to_their_package() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path().join("scratch-home");
        put(temp.path(), "outside.md", "do not read\n");
        put(&home, "unrelated/private.md", "do not read\n");
        put(&home, ".claude/skills/local/SKILL.md", "hand-installed\n");
        link(
            &home,
            ".claude/skills/local/private.md",
            home.join("unrelated/private.md"),
        );
        link(&home, ".claude/skills/off-home", temp.path());
        let adoption =
            discover(&home, &[target("claudecode", None, Some(".claude/skills"))]).unwrap();
        assert!(adoption.skills.is_empty());
        assert!(adoption.files.is_empty());
        assert!(adoption.sources.is_empty());
        assert_eq!(
            adoption.skipped[Path::new(".claude/skills/local")].code,
            Code::SkillUnreadable
        );
        assert!(adoption.skipped[Path::new(".claude/skills/local")]
            .reason
            .contains("outside its skill folder"));
        assert!(adoption.skipped[Path::new(".claude/skills/off-home")]
            .reason
            .contains("outside the adoption home"));

        link(&home, ".codex/AGENTS.md", "../../outside.md");
        let error =
            discover(&home, &[target("codexcli", Some(".codex/AGENTS.md"), None)]).unwrap_err();
        assert!(error.to_string().contains("leaves the adoption home"));
    }

    #[cfg(unix)]
    #[test]
    fn a_tool_alias_keeps_the_shared_skill_and_its_actual_installation_name() {
        let temp = tempfile::tempdir().unwrap();
        let home = temp.path();
        let source = ".agents/skills/portable/SKILL.md";
        let alias = ".claude/skills/local-name";
        put(home, source, "shared skill\n");
        link(home, alias, home.join(".agents/skills/portable"));
        let adoption =
            discover(home, &[target("claudecode", None, Some(".claude/skills"))]).unwrap();
        assert_eq!(adoption.skills.len(), 1);
        assert_eq!(adoption.skills[0].name, "portable");
        assert_eq!(
            adoption.skills[0].locations["claudecode"],
            BTreeSet::from([PathBuf::from(alias)])
        );
        assert!(adoption.files.contains_key(Path::new(alias)));
    }
}
