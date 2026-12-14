// SPDX-License-Identifier: Apache-2.0
//! Locked team rules: the team's owner or an admin locks one `##` rule
//! group on a team Rules page, for safety or for permissions. The locks are
//! kept in their own file beside `team.json` on the team server
//! ([`LOCKS_FILE`]), never in the page, so a lock makes no new approved
//! version and leaves every open offer as it was. They go out with each page
//! in the member manifest ([`super::member_rules`]).
//!
//! While a group is locked, a change that takes it off the page (an accept,
//! a take-back) is refused until it is unlocked; a change to the text under
//! the heading is allowed, and the lock stays on the new text. A lock never
//! widens what someone may read: an admin locks only on a page they may
//! read, and members get the locks of the pages they get.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use wenlan_types::team::{
    team_lock, TeamLockReason, TeamRuleLock, TeamRuleLockAnswer, TeamRuleLockRequest,
    TeamRuleUnlockRequest,
};

use super::{
    approved_head, authority_lock, governor, host_owner, host_scope_names, is_empty_seed,
    name_looks_secret, now, open_lock, readable_page, rule_groups, scope_rules_in, team_path,
    HostedRules, ReviewError, SPACE,
};
use crate::error::WenlanError;
use crate::team::{self, Member, TeamFile};
use crate::team_library;

/// The locks file, beside `team.json`. A team server from before locks
/// ignores it, and then sends every page unlocked.
pub const LOCKS_FILE: &str = "team-rule-locks.json";

/// The longest heading a lock takes, in characters.
const MAX_HEADING_CHARS: usize = 200;

/// The locks file for the team whose `team.json` sits beside `settings_path`.
pub(super) fn locks_path(settings_path: &Path) -> PathBuf {
    team_path(settings_path).with_file_name(LOCKS_FILE)
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct LockFile {
    #[serde(default)]
    locks: Vec<Stored>,
}

/// One lock as the team server keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Stored {
    /// `everyone` for the team-wide page, else the team Space's id (so a
    /// renamed Space keeps its locks).
    page: String,
    heading: String,
    reason: TeamLockReason,
    /// The member id of the owner or admin who locked it.
    by: String,
    at: String,
}

/// Why a lock or unlock was refused; nothing changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockRefusal {
    /// Neither the team's owner nor an admin (now, in the team file).
    NotGovernor,
    NoHeading,
    HeadingTooLong,
    LooksLikeKey,
    /// No page by that name the caller may read, or it has no approved
    /// rules yet.
    NoRulesThere,
    NotOnPage,
    Repeated,
    /// The approved page moved on since the person read it, or a version
    /// of it cannot be read yet.
    Stale,
    /// The locks file is damaged or cannot be read.
    LocksUnreadable,
    /// Markdown and the rule groups split the page differently, so a lock
    /// there would not reach members.
    PageUnclear,
    /// The lock is not as the person saw it: someone else changed it since.
    ChangedSince,
    /// The locks file holds more than one lock for the heading; only the
    /// person on the team host takes them off, all at once.
    LockedTwice,
}

impl LockRefusal {
    /// The stable name a screen keys its own wording on.
    pub fn code(self) -> &'static str {
        match self {
            Self::NotGovernor => "not_governor",
            Self::NoHeading => "no_heading",
            Self::HeadingTooLong => "heading_too_long",
            Self::LooksLikeKey => "looks_like_key",
            Self::NoRulesThere => "no_rules_there",
            Self::NotOnPage => "not_on_page",
            Self::Repeated => "repeated",
            Self::Stale => "stale",
            Self::LocksUnreadable => "locks_unreadable",
            Self::PageUnclear => "page_unclear",
            Self::ChangedSince => "changed_since",
            Self::LockedTwice => "locked_twice",
        }
    }

    /// The refusal a team server's sentence names, when it is one of these.
    pub fn from_sentence(sentence: &str) -> Option<Self> {
        [
            Self::NotGovernor,
            Self::NoHeading,
            Self::HeadingTooLong,
            Self::LooksLikeKey,
            Self::NoRulesThere,
            Self::NotOnPage,
            Self::Repeated,
            Self::Stale,
            Self::LocksUnreadable,
            Self::PageUnclear,
            Self::ChangedSince,
            Self::LockedTwice,
        ]
        .into_iter()
        .find(|refusal| refusal.sentence() == sentence)
    }

    /// The plain sentence for it; it names no team, rule or text.
    pub fn sentence(self) -> &'static str {
        match self {
            Self::NotGovernor => team_lock::NOT_GOVERNOR,
            Self::NoHeading => team_lock::NO_HEADING,
            Self::HeadingTooLong => team_lock::HEADING_TOO_LONG,
            Self::LooksLikeKey => team_lock::LOOKS_LIKE_KEY,
            Self::NoRulesThere => team_lock::NO_RULES_THERE,
            Self::NotOnPage => team_lock::NOT_ON_PAGE,
            Self::Repeated => team_lock::REPEATED,
            Self::Stale => team_lock::STALE,
            Self::LocksUnreadable => team_lock::LOCKS_UNREADABLE,
            Self::PageUnclear => team_lock::PAGE_UNCLEAR,
            Self::ChangedSince => team_lock::CHANGED_SINCE,
            Self::LockedTwice => team_lock::LOCKED_TWICE,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LockError {
    #[error("{}", .0.sentence())]
    Refused(LockRefusal),
    #[error(transparent)]
    Failed(#[from] WenlanError),
}

/// Reads the locks file; a missing one holds no locks. A file that cannot
/// be parsed, or holds a lock no release writes, is refused rather than
/// read as fewer locks: a lock read as gone would let the member's own
/// rule win.
pub(super) fn read_locks(path: &Path) -> Result<Vec<Stored>, LockRefusal> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            log::warn!("[rulesync-team] the team's locks file cannot be read: {error}");
            return Err(LockRefusal::LocksUnreadable);
        }
    };
    let file: LockFile = serde_json::from_slice(&bytes).map_err(|error| {
        log::warn!("[rulesync-team] the team's locks file is damaged: {error}");
        LockRefusal::LocksUnreadable
    })?;
    // Only the file's shape is checked here: the key-like check may grow
    // stricter in a later release, and a lock taken before must still read.
    if file.locks.iter().any(|lock| {
        lock.page.is_empty()
            || lock.by.is_empty()
            || lock.at.is_empty()
            || matches!(
                heading_refusal(&lock.heading),
                Some(LockRefusal::NoHeading | LockRefusal::HeadingTooLong)
            )
    }) {
        log::warn!("[rulesync-team] the team's locks file holds a lock Wenlan never writes");
        return Err(LockRefusal::LocksUnreadable);
    }
    Ok(file.locks)
}

/// Writes the locks in one step: a whole new file replaces the old, so a
/// reader sees the old list or the new one, never part of either. The
/// caller holds the locks file's own lock.
fn write_locks(path: &Path, locks: &[Stored]) -> Result<(), WenlanError> {
    let dir = path
        .parent()
        .ok_or_else(|| WenlanError::Validation(format!("no folder for {}", path.display())))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(
        serde_json::to_string_pretty(&LockFile {
            locks: locks.to_vec(),
        })?
        .as_bytes(),
    )?;
    tmp.flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)
        .map_err(|error| WenlanError::Io(error.error))?;
    Ok(())
}

/// The locks file's own lock, held while it is read and written again, so
/// two locks on different pages never lose one another.
fn lock_the_file(path: &Path) -> Result<fs::File, WenlanError> {
    let file = open_lock(&path.with_extension("lock"))?;
    fs2::FileExt::lock_exclusive(&file)?;
    Ok(file)
}

/// The key a lock names its page by.
pub(super) fn page_key(hosted: &HostedRules) -> &str {
    hosted
        .project
        .as_ref()
        .map_or(SPACE, |project| project.space_id.as_str())
}

/// Why `heading` cannot name a lock, if it cannot.
fn heading_refusal(heading: &str) -> Option<LockRefusal> {
    if heading.trim().is_empty() {
        return Some(LockRefusal::NoHeading);
    }
    if heading.chars().count() > MAX_HEADING_CHARS
        || heading.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
    {
        return Some(LockRefusal::HeadingTooLong);
    }
    if name_looks_secret(heading) {
        return Some(LockRefusal::LooksLikeKey);
    }
    None
}

/// How many rule groups of `body` stand under `heading` (a heading with no
/// rules under it is not a rule group).
fn groups_under(body: &str, heading: &str) -> usize {
    rule_groups(body)
        .iter()
        .filter(|group| group.heading.as_deref() == Some(heading))
        .count()
}

/// The first lock in force on `hosted`'s page (its group stands once on
/// the approved text `head`) that the new text `body` would end: the group
/// is gone, or stands more than once so no one group is locked. A lock
/// whose group is not on `head` already ends nothing. The caller holds the
/// page's lock. A locks file that cannot be read refuses every change.
pub(super) fn removed_lock(
    hosted: &HostedRules,
    head: &str,
    body: &str,
) -> Result<Option<String>, ReviewError> {
    let locks = read_locks(&hosted.locks).map_err(|refusal| {
        ReviewError::Failed(WenlanError::Conflict(refusal.sentence().to_string()))
    })?;
    let page = page_key(hosted);
    Ok(locks
        .into_iter()
        .filter(|lock| lock.page == page)
        .filter(|lock| groups_under(head, &lock.heading) == 1)
        .find(|lock| groups_under(body, &lock.heading) != 1)
        .map(|lock| lock.heading))
}

/// Call after an accepted change made `body` the page's approved text,
/// holding the page's lock: drops the locks on that page whose rule is not
/// on it (once), so a rule shared again later under an old heading is not
/// locked again by a lock nobody remembers. Best effort: a lock left behind
/// still blocks nothing and is not sent.
pub(super) fn drop_orphans(hosted: &HostedRules, body: &str) {
    let path = &hosted.locks;
    let dropped = (|| -> Result<(), WenlanError> {
        let _file = lock_the_file(path)?;
        let Ok(locks) = read_locks(path) else {
            return Ok(());
        };
        let page = page_key(hosted);
        let kept: Vec<Stored> = locks
            .iter()
            .filter(|lock| lock.page != page || groups_under(body, &lock.heading) == 1)
            .cloned()
            .collect();
        if kept.len() != locks.len() {
            write_locks(path, &kept)?;
        }
        Ok(())
    })();
    if let Err(error) = dropped {
        log::warn!("[rulesync-team] a lock whose rule is gone was not dropped: {error}");
    }
}

/// The locks on `hosted`'s page as members receive them with its approved
/// text `body`, by heading. A lock whose group is not on that text is left
/// out (and logged), never sent.
pub(super) fn for_members(
    locks: &[Stored],
    file: &TeamFile,
    hosted: &HostedRules,
    body: &str,
) -> Vec<TeamRuleLock> {
    let page = page_key(hosted);
    let mut out: Vec<TeamRuleLock> = locks
        .iter()
        .filter(|lock| lock.page == page)
        .filter(|lock| {
            let there = groups_under(body, &lock.heading) == 1;
            if !there {
                log::warn!("[rulesync-team] a lock whose rule is not on its page is not sent");
            }
            there
        })
        .map(|lock| TeamRuleLock {
            heading: lock.heading.clone(),
            reason: lock.reason,
            by: file
                .members
                .iter()
                .find(|member| member.id == lock.by)
                .map(|member| member.name.clone()),
            at: lock.at.clone(),
        })
        .collect();
    out.sort_by(|a, b| a.heading.cmp(&b.heading));
    out
}

/// Every lock, for the member manifest: read once per answer.
pub(super) fn all_locks(settings_path: &Path) -> Result<Vec<Stored>, WenlanError> {
    read_locks(&locks_path(settings_path))
        .map_err(|refusal| WenlanError::Conflict(refusal.sentence().to_string()))
}

/// Who asks for a lock: the person on the team host (its owner), or a
/// member the team listener authenticated, with their team-library reader.
enum Actor<'a> {
    Host,
    Reader(&'a team_library::Reader),
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Locks the rule group under `request.heading` on the host's page
/// for `request.space`, as its owner.
pub fn host_lock(
    settings_path: &Path,
    request: &TeamRuleLockRequest,
) -> Result<TeamRuleLockAnswer, LockError> {
    change(
        settings_path,
        Actor::Host,
        &request.space,
        &request.heading,
        Some((request.reason, &request.head)),
        &request.undo,
        &[],
    )
}

/// Call only after authenticating the person on the team host's loopback
/// daemon. Takes the lock off a rule group, as the team's owner.
pub fn host_unlock(
    settings_path: &Path,
    request: &TeamRuleUnlockRequest,
) -> Result<TeamRuleLockAnswer, LockError> {
    change(
        settings_path,
        Actor::Host,
        &request.space,
        &request.heading,
        None,
        &request.undo,
        &request.copies,
    )
}

/// Call only for a member the team listener authenticated and found to
/// govern the team's Rules, with their team-library `reader`. Locks a rule
/// group on a page they may read, recorded as theirs. A page they may not
/// read is refused as having no rules there.
pub fn member_lock(
    settings_path: &Path,
    reader: &team_library::Reader,
    request: &TeamRuleLockRequest,
) -> Result<TeamRuleLockAnswer, LockError> {
    change(
        settings_path,
        Actor::Reader(reader),
        &request.space,
        &request.heading,
        Some((request.reason, &request.head)),
        &request.undo,
        &[],
    )
}

/// [`member_lock`]'s unlock: any governor who may read the page may take
/// any lock off it, not only the one who set it.
pub fn member_unlock(
    settings_path: &Path,
    reader: &team_library::Reader,
    request: &TeamRuleUnlockRequest,
) -> Result<TeamRuleLockAnswer, LockError> {
    change(
        settings_path,
        Actor::Reader(reader),
        &request.space,
        &request.heading,
        None,
        &request.undo,
        &[],
    )
}

/// The member who governs and the page, as the team file says now.
fn governed_page(
    file: &TeamFile,
    settings_path: &Path,
    actor: &Actor<'_>,
    space: &str,
) -> Result<(Member, HostedRules), LockError> {
    let known = host_scope_names(file, settings_path)?
        .iter()
        .any(|name| name == space);
    match actor {
        Actor::Host => {
            let owner =
                host_owner(file).map_err(|_| LockError::Refused(LockRefusal::NotGovernor))?;
            let hosted = known
                .then(|| scope_rules_in(file, settings_path, space))
                .transpose()?
                .flatten()
                .ok_or(LockError::Refused(LockRefusal::NoRulesThere))?;
            Ok((owner, hosted))
        }
        Actor::Reader(reader) => {
            let member =
                governor(file, reader).map_err(|_| LockError::Refused(LockRefusal::NotGovernor))?;
            // A page the governor may not read is not there for them.
            let hosted = known
                .then(|| readable_page(file, settings_path, reader, space))
                .flatten()
                .ok_or(LockError::Refused(LockRefusal::NoRulesThere))?;
            Ok((member, hosted))
        }
    }
}

/// Locks (`lock` is the reason and the approved version the person read)
/// or unlocks (`None`) the rule group under `heading` on the page for
/// `space`. Under the authority lock, then the page's lock (so an accept on
/// the same page waits, and checks the locks after), then the locks file's.
fn change(
    settings_path: &Path,
    actor: Actor<'_>,
    space: &str,
    heading: &str,
    lock: Option<(TeamLockReason, &str)>,
    expected: &str,
    seen_copies: &[String],
) -> Result<TeamRuleLockAnswer, LockError> {
    // An unlock checks the heading's shape only: a lock taken before a
    // stricter key-like check must still come off.
    match heading_refusal(heading) {
        Some(LockRefusal::LooksLikeKey) if lock.is_none() => {}
        Some(refusal) => return Err(LockError::Refused(refusal)),
        None => {}
    }
    let team_path = team_path(settings_path);
    let _authority = authority_lock(&team_path)?;
    let file = team::read_team(&team_path)?;
    let (member, hosted) = governed_page(&file, settings_path, &actor, space)?;
    let _page = hosted.lock()?;
    if let Some((_, seen)) = lock {
        let history = hosted.history();
        let head = approved_head(&history, &hosted.page_id)
            .map_err(|_| LockError::Refused(LockRefusal::Stale))?
            .filter(|head| !is_empty_seed(&hosted, head) && !head.page.body.trim().is_empty())
            .ok_or(LockError::Refused(LockRefusal::NoRulesThere))?;
        // A version not read yet could be newer than this head.
        if history.skipped > 0 || head.sha != seen {
            return Err(LockError::Refused(LockRefusal::Stale));
        }
        match groups_under(&head.page.body, heading) {
            0 => return Err(LockError::Refused(LockRefusal::NotOnPage)),
            1 => {}
            _ => return Err(LockError::Refused(LockRefusal::Repeated)),
        }
        // Members drop every lock on a page that does not split cleanly.
        if !super::splits_like_markdown(&head.page.body) {
            return Err(LockError::Refused(LockRefusal::PageUnclear));
        }
    }
    let path = &hosted.locks;
    let _file = lock_the_file(path)?;
    let mut locks = read_locks(path).map_err(LockError::Refused)?;
    let page = page_key(&hosted).to_string();
    let same = |stored: &Stored| stored.page == page && stored.heading == heading;
    // A file that holds the same lock twice (a hand edit, a copy put back)
    // is changed only by the person on the team host, who saw every copy:
    // all of them go, and only while they are still the ones seen.
    let mut copies: Vec<&str> = locks
        .iter()
        .filter(|stored| same(stored))
        .map(|stored| stored.at.as_str())
        .collect();
    let mut seen: Vec<&str> = seen_copies.iter().map(String::as_str).collect();
    copies.sort_unstable();
    seen.sort_unstable();
    // The copies the person saw are the ones there now, also when only one
    // is left.
    if !seen.is_empty() && copies.len() < 2 && seen != copies {
        return Err(LockError::Refused(LockRefusal::ChangedSince));
    }
    if copies.len() > 1 {
        if lock.is_some() || !matches!(actor, Actor::Host) || seen.is_empty() {
            return Err(LockError::Refused(LockRefusal::LockedTwice));
        }
        if seen != copies {
            return Err(LockError::Refused(LockRefusal::ChangedSince));
        }
        let was = locks.iter().find(|stored| same(stored)).map(|s| s.reason);
        locks.retain(|stored| !same(stored));
        write_locks(path, &locks)?;
        return Ok(TeamRuleLockAnswer {
            space: space.to_string(),
            heading: heading.to_string(),
            locked: false,
            reason: None,
            unchanged: false,
            note: None,
            team: None,
            at: None,
            was,
        });
    }
    let at = locks.iter().position(same);
    // The change goes ahead only while the lock is still as the person saw
    // it: a first Lock never replaces a lock another admin set in between,
    // and an Undo never undoes theirs.
    if at.map_or("", |index| locks[index].at.as_str()) != expected {
        return Err(LockError::Refused(LockRefusal::ChangedSince));
    }
    let kept_at = at.map(|index| locks[index].at.clone());
    let was = at.map(|index| locks[index].reason);
    let answer = |locked: bool,
                  reason: Option<TeamLockReason>,
                  unchanged: bool,
                  at: Option<String>| TeamRuleLockAnswer {
        space: space.to_string(),
        heading: heading.to_string(),
        locked,
        reason,
        unchanged,
        note: (locked && !unchanged).then(|| team_lock::OLDER_MEMBERS.to_string()),
        team: None,
        at,
        was,
    };
    match (lock, at) {
        (Some((reason, _)), Some(index)) if locks[index].reason == reason => {
            Ok(answer(true, Some(reason), true, kept_at))
        }
        (Some((reason, _)), _) => {
            let set_at = now();
            locks.retain(|stored| !same(stored));
            locks.push(Stored {
                page,
                heading: heading.to_string(),
                reason,
                by: member.id,
                at: set_at.clone(),
            });
            write_locks(path, &locks)?;
            Ok(answer(true, Some(reason), false, Some(set_at)))
        }
        (None, None) => Ok(answer(false, None, true, None)),
        (None, _) => {
            locks.retain(|stored| !same(stored));
            write_locks(path, &locks)?;
            Ok(answer(false, None, false, None))
        }
    }
}

#[cfg(test)]
#[path = "rulesync_team_locks_test.rs"]
mod tests;
