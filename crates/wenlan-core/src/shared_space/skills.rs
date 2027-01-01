// SPDX-License-Identifier: Apache-2.0
//! The library's skills: the ones the person gives every AI tool, the same
//! on each of their own computers through the library folder.
//!
//! ```text
//! <engine>/members/<member>/skills/<name>/<sha256>.wlv
//! ```
//!
//! A version is written like one of [`rules`](super::rules); its text is the
//! skill's files as JSON (path to text). This module works out what goes
//! each way and writes the folder. What arrives is only an offer: the daemon
//! takes it the way it takes a skill an AI tool saved, so a plain one goes to
//! the tools with Undo, and one that can run something waits for the person,
//! on each computer.
//!
//! Edits made on two computers are put together ([`joined`]) where they are
//! in different places. Where both changed the same lines of a file, the
//! newest is used, and the library keeps the other text beside the skill
//! ([`KeptText`]) until the person says which one stays ([`settle`]). It is no
//! file of the skill, so no AI tool gets it.
//! Two skills that already differed when the computers met both stay, until
//! one of them changes. Taking a skill out here leaves it on the other
//! computers, and it does not come back until it changes there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::merge::merge3;
use super::rules::{
    and_replaced, has_hidden_character, read_versions, still_there, that_joins, write_text, Kept,
    RuleVersion, Written, MAX_BYTES,
};
use super::version::{head_of, is_lost, sha256_hex, write_version_under, SKILLS_DIR};
use super::{common_base, common_bases, share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use wenlan_types::rulesync_skill::{
    MAX_SAVED_SKILL_BYTES, MAX_SAVED_SKILL_FILES, MAX_SAVED_SKILL_FILE_BYTES,
};
use wenlan_types::shared_space::{NotSynced, NotSyncedWhy};

use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::rulesync_skill::{preview, skill_name, SkillFiles};
use crate::skill_registry::{front_matter_text, PREVIEW_CHARS};

/// A skill's files: path to text.
pub type SkillTexts = BTreeMap<String, String>;

/// A skill another computer added or changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub name: String,
    pub files: SkillTexts,
    version: String,
}

/// What this computer last saw of one skill.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Seen {
    /// The sha256 of its files here; empty when it was not here.
    here: String,
    /// The library's version that is here or was offered.
    there: String,
    /// The library's version the files here are, or were before a change made
    /// here. Not `there` while an offer waits for the person.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    ours: String,
    /// The versions `ours` replaced. Were it lost before it was sent, as in a
    /// power cut, these say what changed here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    before: Vec<String>,
}

impl Seen {
    /// The files here became those of a version another computer wrote, as
    /// when the person says yes to an offer. That is no change made here, also
    /// when the library has a newer version by now.
    fn take(&mut self, versions: &[RuleVersion], digest: &str) {
        if self.here == digest {
            return;
        }
        let known = and_replaced(versions, std::slice::from_ref(&self.ours));
        let taken = versions.iter().rev().find(|version| {
            !known.contains(&version.sha) && sha256_hex(version.file.text.as_bytes()) == digest
        });
        if let Some(taken) = taken {
            self.here = digest.to_owned();
            self.ours = taken.sha.clone();
        }
    }

    /// What was seen before `ours`, which is gone from the folder. `earlier`
    /// are the versions it replaced that are still there.
    fn before_it_was_lost(
        &self,
        versions: &[RuleVersion],
        earlier: &[RuleVersion],
    ) -> Option<Self> {
        let last = head_of(earlier)?.winner;
        Some(Self {
            here: sha256_hex(last.file.text.as_bytes()),
            there: if is_lost(versions, &self.there) {
                last.sha.clone()
            } else {
                self.there.clone()
            },
            ours: last.sha.clone(),
            before: and_replaced(versions, &last.file.parents),
        })
    }
}

type AllSeen = BTreeMap<String, Seen>;

fn seen_key() -> String {
    format!("shared_space.seen_skills:{LIBRARY_KEY}")
}

async fn load(db: &MemoryDB) -> Result<AllSeen, WenlanError> {
    Ok(match db.get_app_metadata(&seen_key()).await? {
        Some(raw) => serde_json::from_str(&raw).unwrap_or_default(),
        None => AllSeen::default(),
    })
}

/// The skills this computer has.
#[derive(Debug, Clone, Default)]
pub struct Mine {
    /// The ones that travel.
    pub travel: BTreeMap<String, SkillTexts>,
    /// The names of the ones that stay on this computer: nothing goes out or
    /// comes in under them.
    pub stay: BTreeSet<String>,
    /// The ones among them the person would expect elsewhere, and why not.
    pub not_synced: Vec<NotSynced>,
}

/// Why a skill cannot travel, `None` when it can. `refused` says no other
/// computer would take it.
pub fn why_not(files: &SkillFiles, refused: bool) -> Option<NotSyncedWhy> {
    let texts: Option<Vec<&str>> = files
        .values()
        .map(|bytes| std::str::from_utf8(bytes).ok())
        .collect();
    let Some(texts) = texts else {
        return Some(NotSyncedWhy::NotText);
    };
    if !refused {
        return None;
    }
    let bytes = || texts.iter().map(|text| text.len());
    Some(
        if files.len() > MAX_SAVED_SKILL_FILES
            || bytes().any(|bytes| bytes > MAX_SAVED_SKILL_FILE_BYTES)
            || bytes().sum::<usize>() > MAX_SAVED_SKILL_BYTES
            || texts
                .iter()
                .any(|text| text.chars().nth(PREVIEW_CHARS).is_some())
        {
            NotSyncedWhy::TooLarge
        } else if texts.iter().any(|text| has_hidden_character(text)) {
            NotSyncedWhy::HiddenCharacters
        } else {
            NotSyncedWhy::Unsupported
        },
    )
}

/// What a pass found.
#[derive(Debug, Default)]
pub struct Found {
    /// Skills that changed on another computer. [`offered`] says which were
    /// passed on; the others are found again on the next pass.
    pub offers: Vec<Offer>,
    /// Skills whose newest version is again the one here, so an earlier offer
    /// that still waits is out of date.
    pub settled: Vec<String>,
}

/// Put the skills here into the library folder where they changed, and answer
/// with what changed there.
pub async fn exchange(
    db: &MemoryDB,
    settings_path: &Path,
    mine: &Mine,
) -> Result<Found, WenlanError> {
    let Some((settings, folder)) = library(settings_path)? else {
        return Ok(Found::default());
    };
    super::say_not_synced(settings_path, "skills", mine.not_synced.clone());
    super::forget_held_of_other_folder(db, &seen_key(), &folder).await?;
    let mut seen = load(db).await?;
    let before = seen.clone();
    let mine = mine.clone();
    let (seen, found) = tokio::task::spawn_blocking(move || {
        let found = pass(&settings, &folder, &mine, &mut seen);
        (seen, found)
    })
    .await
    .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?;
    if seen != before {
        db.set_app_metadata(&seen_key(), &serde_json::to_string(&seen)?)
            .await?;
    }
    found
}

/// The person's list has this offer now, or the tools do. Look once more with
/// [`exchange`] afterwards, so what was just taken is not later mistaken for
/// a change made here.
pub async fn offered(db: &MemoryDB, offer: &Offer) -> Result<(), WenlanError> {
    let mut seen = load(db).await?;
    seen.entry(offer.name.clone()).or_default().there = offer.version.clone();
    db.set_app_metadata(&seen_key(), &serde_json::to_string(&seen)?)
        .await
}

fn pass(
    settings: &ShareSettings,
    folder: &Path,
    mine: &Mine,
    seen: &mut AllSeen,
) -> Result<Found, WenlanError> {
    let mut read = read_versions(folder, SKILLS_DIR, a_skill)?;
    let mut found = Found::default();
    let names = mine.travel.keys().chain(read.parts.keys()).cloned();
    for name in &names.collect::<BTreeSet<String>>() {
        if read.unread.contains(name) || mine.stay.contains(name) {
            continue;
        }
        let mut versions = read.parts.remove(name).unwrap_or_default();
        let mut before = seen.get(name).cloned();
        let lost = before
            .as_ref()
            .filter(|it| !it.ours.is_empty() && is_lost(&versions, &it.ours));
        if let Some(lost) = lost {
            // It may have replaced a joined version that is lost as well.
            let mut earlier = still_there(&versions, &lost.before);
            let again = join_all(settings, folder, name, &mut earlier)?;
            versions.extend(again);
            before = lost.before_it_was_lost(&versions, &earlier).or(before);
        }
        join_all(settings, folder, name, &mut versions)?;
        let versions = versions.as_slice();
        let head: Option<(&RuleVersion, SkillTexts)> = match head_of(versions) {
            Some(head) => match serde_json::from_str(&head.winner.file.text) {
                Ok(files) => Some((head.winner, files)),
                Err(error) => {
                    log::warn!("[shared_space] the skill {name} cannot be read: {error}");
                    continue;
                }
            },
            None => None,
        };
        let here = mine.travel.get(name);
        let digest = match here {
            Some(files) => sha256_hex(serde_json::to_string(files)?.as_bytes()),
            None => String::new(),
        };
        if let Some(seen) = &mut before {
            seen.take(versions, &digest);
        }
        let changed_here = before.as_ref().is_some_and(|before| before.here != digest);
        let mut ours = before.as_ref().map(|it| it.ours.clone());
        let mut replaced = Vec::new();
        let there = match (here, head) {
            // The same on both sides.
            (Some(here), Some((version, files))) if *here == files => {
                if before.is_some_and(|before| before.there != version.sha) {
                    found.settled.push(name.clone());
                }
                ours = Some(version.sha.clone());
                version.sha.clone()
            }
            // Taken out here: that is all the person said.
            (None, None) => continue,
            (Some(here), head) if head.is_none() || changed_here => {
                let parents = versions_replaced(versions, ours.as_deref());
                replaced = and_replaced(versions, &parents);
                let text = serde_json::to_string(here)?;
                let kept = kept_by(versions, &still_there(versions, &parents), here);
                match write_text(settings, folder, SKILLS_DIR, name, parents, text, kept)? {
                    Some(sha) => {
                        ours = Some(sha.clone());
                        sha
                    }
                    None => continue,
                }
            }
            // Two of the same name that never met, here or there: nobody said
            // which one is meant.
            (Some(_), Some((version, _)))
                if before.is_none() || version.file.parents.is_empty() =>
            {
                version.sha.clone()
            }
            (_, Some((version, files))) => {
                let known = before.map(|before| before.there).unwrap_or_default();
                if known != version.sha {
                    found.offers.push(Offer {
                        name: name.clone(),
                        files,
                        version: version.sha.clone(),
                    });
                }
                known
            }
            (Some(_), None) => continue,
        };
        let ours = ours.unwrap_or_default();
        if let Some(version) = versions.iter().find(|version| version.sha == ours) {
            replaced = and_replaced(versions, &version.file.parents);
        }
        seen.insert(
            name.clone(),
            Seen {
                here: digest,
                there,
                ours,
                before: replaced,
            },
        );
    }
    Ok(found)
}

/// What a version written now replaces: every one that nothing replaced yet,
/// but not an edit of `last`, the version the files here were, that was made
/// elsewhere at the same time. [`joining`] puts that one and this together.
fn versions_replaced(versions: &[RuleVersion], last: Option<&str>) -> Vec<String> {
    let leaves = head_of(versions).map(|head| head.leaves);
    let mut leaves = leaves.unwrap_or_default();
    if let Some(last) = versions.iter().find(|one| Some(one.sha.as_str()) == last) {
        leaves.retain(|leaf| {
            leaf.file.text == last.file.text || common_base(versions, last, leaf).is_none()
        });
        if !leaves.iter().any(|leaf| leaf.sha == last.sha) {
            leaves.push(last);
        }
    }
    leaves.iter().map(|leaf| leaf.sha.clone()).collect()
}

/// Put every two edits made at the same time together, and answer with the
/// versions that do, which `versions` has now too.
fn join_all(
    settings: &ShareSettings,
    folder: &Path,
    name: &str,
    versions: &mut Vec<RuleVersion>,
) -> Result<Vec<RuleVersion>, WenlanError> {
    let had = versions.len();
    while let Some(file) = joining(name, versions) {
        let text = serde_json::to_string(&file)?;
        let (sha, _) = write_version_under(folder, SKILLS_DIR, &settings.member_id, name, &text)?;
        versions.push(RuleVersion { sha, file });
    }
    Ok(versions[had..].to_vec())
}

/// The version that puts two edits made at the same time together, when there
/// are any. Skills that never were the same one stay apart, and so do edits
/// that together are more than a skill may hold: there the newest wins.
fn joining(name: &str, versions: &[RuleVersion]) -> Option<Written> {
    let leaves = head_of(versions)?.leaves;
    let same = |one: &Written, other: &Written| {
        (&one.text, &one.kept, &one.settled) == (&other.text, &other.kept, &other.settled)
    };
    leaves.iter().enumerate().find_map(|(at, newest)| {
        leaves[at + 1..]
            .iter()
            .filter(|other| !same(&newest.file, &other.file))
            .find_map(|other| join(name, versions, newest, other))
    })
}

fn join(
    name: &str,
    versions: &[RuleVersion],
    newest: &RuleVersion,
    other: &RuleVersion,
) -> Option<Written> {
    let before = files_before(versions, newest, other, 0)?;
    let (mut files, left_over) = joined(&before, &files_of(newest)?, &files_of(other)?);
    let mut both = [newest.clone(), other.clone()];
    for (file, text) in left_over {
        let ours = brought_in(versions, newest, file.clone());
        let theirs = brought_in(versions, other, file.clone());
        // Of these two the person chose the other one already.
        if other.file.settled.contains(&ours) && !newest.file.settled.contains(&theirs) {
            files.insert(file, text);
        } else {
            both[1].file.kept.push(theirs);
        }
    }
    let text = serde_json::to_string(&files).ok()?;
    if text.len() > MAX_BYTES {
        return None;
    }
    let mut version = that_joins(&[newest, other], text);
    [version.kept, version.settled] = kept_by(versions, &both, &files);
    is_whole(name, files).ok()?;
    Some(version)
}

/// Every computer could save the skill with these files.
fn is_whole(name: &str, files: SkillTexts) -> anyhow::Result<()> {
    let files = files
        .into_iter()
        .map(|(path, text)| (path.into(), text.into_bytes()));
    preview(name, &files.collect()).map(|_| ())
}

fn files_of(version: &RuleVersion) -> Option<SkillTexts> {
    serde_json::from_str(&version.file.text).ok()
}

/// How far back edits that crossed more than once are put together.
const MAX_CROSSED: usize = 8;

/// The files both sides started from; `None` when they never were the same
/// skill. When their edits crossed there are several versions to start from,
/// which are put together the same way. Where that does not say what a file
/// was, it is left out: nobody took out a file, or a line, that only some had.
fn files_before(
    versions: &[RuleVersion],
    one: &RuleVersion,
    other: &RuleVersion,
    crossed: usize,
) -> Option<SkillTexts> {
    let bases = common_bases(versions, one, other);
    let (first, more) = bases.split_first()?;
    let mut before = files_of(first)?;
    for also in more {
        let texts = files_of(also)?;
        let earlier = (crossed < MAX_CROSSED)
            .then(|| files_before(versions, first, also, crossed + 1))
            .flatten();
        if let Some(earlier) = earlier {
            let (both, unclear) = joined(&earlier, &before, &texts);
            before = both;
            before.retain(|path, _| !unclear.contains_key(path));
        } else {
            before.retain(|path, text| texts.get(path) == Some(text));
        }
    }
    Some(before)
}

/// The text `file` has in `version`, named by the version that brought it in.
fn brought_in(versions: &[RuleVersion], version: &RuleVersion, file: String) -> Kept {
    let text = |of: &RuleVersion| files_of(of).and_then(|mut files| files.remove(&file));
    let mut from = version;
    // Each step goes to an older version, and there are only so many.
    for _ in versions {
        let same = |it: &&RuleVersion| {
            from.file.parents.contains(&it.sha) && text(it).is_some() && text(it) == text(from)
        };
        let Some(earlier) = versions.iter().filter(same).min_by_key(|it| &it.sha) else {
            break;
        };
        from = earlier;
    }
    let version = from.sha.clone();
    Kept { file, version }
}

/// What a version that replaces `parents` and holds `files` goes on keeping,
/// and what is settled. A text that is in use is neither: it needs no keeping,
/// and it is kept again if another computer's edit takes its place.
fn kept_by(
    versions: &[RuleVersion],
    parents: &[RuleVersion],
    files: &SkillTexts,
) -> [Vec<Kept>; 2] {
    let all = |of: fn(&Written) -> &Vec<Kept>| -> BTreeSet<Kept> {
        parents
            .iter()
            .flat_map(|one| of(&one.file))
            .cloned()
            .collect()
    };
    let in_use = |one: &Kept| text_of(versions, one).as_ref() == files.get(&one.file);
    let (mut settled, mut kept) = (all(|file| &file.settled), all(|file| &file.kept));
    settled.retain(|one| !in_use(one));
    kept.retain(|one| !settled.contains(one) && !in_use(one));
    [kept.into_iter().collect(), settled.into_iter().collect()]
}

fn text_of(versions: &[RuleVersion], kept: &Kept) -> Option<String> {
    let version = versions.iter().find(|one| one.sha == kept.version)?;
    files_of(version)?.remove(&kept.file)
}

/// Whether a SKILL.md has more than its header. Each computer can take out
/// the part the other one left.
fn says_something(skill_md: &str) -> bool {
    let mut lines = skill_md.trim_start().lines();
    if front_matter_text(skill_md).is_some() {
        lines.next();
        lines.find(|line| line.trim_end() == "---");
    }
    lines.any(|line| !line.trim().is_empty())
}

/// `newest` and `other`, both edits of `base`, as one skill, and the texts of
/// `other` that it has no place for.
fn joined(base: &SkillTexts, newest: &SkillTexts, other: &SkillTexts) -> (SkillTexts, SkillTexts) {
    let (mut all, mut left_over) = (SkillTexts::new(), SkillTexts::new());
    let paths: BTreeSet<&String> = newest.keys().chain(other.keys()).collect();
    for path in paths {
        let was = base.get(path);
        let (new, old) = (newest.get(path), other.get(path));
        let stays = match (new, old) {
            _ if new == old || old == was => new.cloned(),
            _ if new == was => old.cloned(),
            (Some(new), Some(old)) => {
                let both = was
                    .and_then(|was| merge3(was, new, old))
                    .filter(|both| path != "SKILL.md" || says_something(both));
                if both.is_none() {
                    left_over.insert(path.clone(), old.clone());
                }
                both.or_else(|| Some(new.clone()))
            }
            // A file one side took out and the other changed stays.
            _ => new.or(old).cloned(),
        };
        if let Some(text) = stays {
            all.insert(path.clone(), text);
        }
    }
    (all, left_over)
}

// ===== The texts no one chose yet =====

/// A text the library keeps beside a skill: two computers changed the same
/// lines of a file, and the other one is in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptText {
    pub skill: String,
    pub file: String,
    pub text: String,
    /// The file's text in use; `None` when the skill has the file no more.
    pub in_use: Option<String>,
    /// When it was written, RFC 3339.
    pub at: String,
    /// The computer it was written on, when that is known.
    pub computer: Option<String>,
    pub this_computer: bool,
}

/// Every text the library keeps beside a skill. Empty when this computer
/// shares no library, or its folder is not there.
pub async fn kept(settings_path: &Path) -> Result<Vec<KeptText>, WenlanError> {
    let Some((settings, folder)) = library(settings_path)? else {
        return Ok(Vec::new());
    };
    in_background(move || kept_in(&settings, &folder)).await
}

/// The person was `shown` these texts of one file, each beside the one in
/// use, and `stays` is what they said: one of them, or `None` to leave the
/// file out. The library drops the others on every computer, and the ones it
/// was not told about still wait. Save the skill with it here too, the way
/// any change is saved.
///
/// `false`, and nothing changes, when the text in use is not the one they saw
/// any more: ask again with the new one.
pub async fn settle(
    settings_path: &Path,
    shown: &[KeptText],
    stays: Option<&str>,
) -> Result<bool, WenlanError> {
    let Some((settings, folder)) = library(settings_path)? else {
        return Ok(false);
    };
    let (shown, stays) = (shown.to_vec(), stays.map(str::to_owned));
    in_background(move || settle_in(&settings, &folder, &shown, stays)).await
}

/// This computer's share of the library, and the folder the versions are in.
fn library(settings_path: &Path) -> Result<Option<(ShareSettings, PathBuf)>, WenlanError> {
    let Some(settings) = share_settings_at(settings_path, &Scope::Library)? else {
        return Ok(None);
    };
    let folder = super::library::engine_folder(Path::new(&settings.folder));
    let there = !settings.read_only && matches!(super::read_space_file(&folder), Ok(Some(_)));
    Ok(there.then_some((settings, folder)))
}

async fn in_background<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, WenlanError> + Send + 'static,
) -> Result<T, WenlanError> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|error| WenlanError::Generic(format!("shared folder task: {error}")))?
}

fn kept_in(settings: &ShareSettings, folder: &Path) -> Result<Vec<KeptText>, WenlanError> {
    let computers = super::read_space_file(folder)?.map(|space| space.devices);
    let computers = computers.unwrap_or_default();
    let read = read_versions(folder, SKILLS_DIR, a_skill)?;
    let mut found = Vec::new();
    for (skill, versions) in read.parts {
        let Some(head) = head_of(&versions) else {
            continue;
        };
        let files = files_of(head.winner).unwrap_or_default();
        for kept in &head.winner.file.kept {
            let version = versions.iter().find(|one| one.sha == kept.version);
            let (Some(version), Some(text)) = (version, text_of(&versions, kept)) else {
                continue;
            };
            let from = &version.file.from;
            let computer = computers.iter().find(|one| one.id == *from);
            found.push(KeptText {
                skill: skill.clone(),
                in_use: files.get(&kept.file).cloned(),
                file: kept.file.clone(),
                text,
                at: version.file.at.clone(),
                computer: computer.map(|one| one.name.clone()),
                this_computer: !from.is_empty() && *from == settings.device_id,
            });
        }
    }
    Ok(found)
}

fn settle_in(
    settings: &ShareSettings,
    folder: &Path,
    shown: &[KeptText],
    stays: Option<String>,
) -> Result<bool, WenlanError> {
    let Some(KeptText { skill, file, .. }) = shown.first() else {
        return Ok(false);
    };
    let read = read_versions(folder, SKILLS_DIR, a_skill)?;
    if read.unread.contains(skill) {
        return Err(WenlanError::Validation(format!(
            "The library is still arriving on this computer. Try {skill} again in a minute."
        )));
    }
    let versions = read.parts.get(skill).map(Vec::as_slice).unwrap_or_default();
    let Some(winner) = head_of(versions).map(|head| head.winner) else {
        return Ok(false);
    };
    let mut files = files_of(winner).unwrap_or_default();
    let in_use = files.get(file).cloned();
    let seen = |one: &KeptText| (&one.skill, &one.file, &one.in_use) == (skill, file, &in_use);
    if !shown.iter().all(seen) {
        return Ok(false);
    }
    let (mut settled, kept): (Vec<Kept>, Vec<Kept>) =
        winner.file.kept.iter().cloned().partition(|one| {
            let text = text_of(versions, one);
            one.file == *file && shown.iter().any(|seen| text.as_ref() == Some(&seen.text))
        });
    if in_use.is_some() && in_use != stays {
        settled.push(brought_in(versions, winner, file.clone()));
    }
    // The one that stays is in use now, not turned down.
    settled.retain(|one| stays.is_none() || text_of(versions, one) != stays);
    settled.extend(winner.file.settled.iter().cloned());
    settled.sort();
    settled.dedup();
    match stays {
        Some(text) => files.insert(file.clone(), text),
        None => files.remove(file),
    };
    let text = serde_json::to_string(&files)?;
    is_whole(skill, files).map_err(|error| WenlanError::Validation(error.to_string()))?;
    let parents = vec![winner.sha.clone()];
    let kept = [kept, settled];
    let written = write_text(settings, folder, SKILLS_DIR, skill, parents, text, kept)?;
    Ok(written.is_some())
}

/// How many skills the library in this folder holds.
pub(super) fn how_many_in(folder: &Path) -> Result<usize, WenlanError> {
    Ok(read_versions(folder, SKILLS_DIR, a_skill)?.parts.len())
}

fn a_skill(id: &str) -> Option<String> {
    skill_name(id).then(|| id.to_owned())
}

#[cfg(test)]
#[path = "skills_test.rs"]
mod tests;
