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
    and_replaced, read_versions, still_there, that_joins, write_text, Kept, RuleVersion, Written,
};
use super::version::{head_of, is_lost, sha256_hex, write_version_under, SKILLS_DIR};
use super::{common_base, common_bases, share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::rulesync_skill::{preview, skill_name};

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

    /// What was seen before `ours`, which is gone from the folder.
    fn before_it_was_lost(&self, versions: &[RuleVersion]) -> Option<Self> {
        let earlier = still_there(versions, &self.before);
        let last = head_of(&earlier)?.winner;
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
        if let Some(version) = joining(name, &versions) {
            let file = serde_json::to_string(&version)?;
            let (sha, _) =
                write_version_under(folder, SKILLS_DIR, &settings.member_id, name, &file)?;
            versions.push(RuleVersion { sha, file: version });
        }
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
        let mut before = seen.get(name).cloned();
        let lost = before
            .as_ref()
            .filter(|it| !it.ours.is_empty() && is_lost(versions, &it.ours));
        if let Some(earlier) = lost.and_then(|it| it.before_it_was_lost(versions)) {
            before = Some(earlier);
        }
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
                let kept = kept_by(versions, &parents, here);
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

/// The version that puts edits made at the same time together, when there are
/// any. Skills that never were the same one stay apart, and so do edits that
/// together are more than a skill may hold: there the newest wins.
fn joining(name: &str, versions: &[RuleVersion]) -> Option<Written> {
    let leaves = head_of(versions)?.leaves;
    leaves.iter().find_map(|first| {
        let mut edits = leaves.clone();
        edits.retain(|leaf| common_base(versions, first, leaf).is_some());
        let one = edits
            .iter()
            .all(|leaf| leaf.file.text == first.file.text && leaf.file.kept == first.file.kept);
        (!one).then(|| join(name, versions, &edits)).flatten()
    })
}

fn join(name: &str, versions: &[RuleVersion], edits: &[&RuleVersion]) -> Option<Written> {
    let files = |version: &RuleVersion| -> Option<SkillTexts> {
        serde_json::from_str(&version.file.text).ok()
    };
    let (newest, others) = edits.split_first()?;
    let mut all = files(newest)?;
    let mut kept = newest.file.kept.clone();
    for other in others {
        let bases = common_bases(versions, newest, other);
        // What only some of them kept was not settled since.
        let settled = |one: &Kept| {
            let held = |all: &[Kept]| all.iter().any(|it| same_text(it, one));
            !bases.is_empty()
                && bases.iter().all(|base| held(&base.file.kept))
                && !(held(&newest.file.kept) && held(&other.file.kept))
        };
        kept.extend(other.file.kept.iter().cloned());
        kept.retain(|one| !settled(one));
        let bases: Vec<SkillTexts> = bases
            .iter()
            .map(|base| files(base))
            .collect::<Option<_>>()?;
        let (both, left_over) = joined(&files_before(bases), &all, &files(other)?);
        all = both;
        kept.extend(left_over.into_iter().map(|(file, text)| Kept {
            file,
            text,
            at: other.file.at.clone(),
            from: other.file.from.clone(),
        }));
    }
    let mut version = that_joins(edits, serde_json::to_string(&all).ok()?);
    version.kept = in_order(kept, &all);
    let files = all
        .into_iter()
        .map(|(path, text)| (path.into(), text.into_bytes()));
    preview(name, &files.collect()).ok()?;
    (!version.is_too_long()).then_some(version)
}

fn same_text(one: &Kept, other: &Kept) -> bool {
    (&one.file, &one.text) == (&other.file, &other.text)
}

/// Each text once, and none that is in use.
fn in_order(mut kept: Vec<Kept>, files: &SkillTexts) -> Vec<Kept> {
    kept.retain(|one| files.get(&one.file) != Some(&one.text));
    kept.sort();
    kept.dedup_by(|one, other| same_text(one, other));
    kept
}

/// What a version that replaces `parents` goes on keeping. One of them that
/// another replaced has no say: what it kept may be settled since.
fn kept_by(versions: &[RuleVersion], parents: &[String], files: &SkillTexts) -> Vec<Kept> {
    let parents = still_there(versions, parents);
    let older: BTreeSet<String> = parents
        .iter()
        .flat_map(|parent| and_replaced(versions, &parent.file.parents))
        .collect();
    let newest = parents.iter().filter(|parent| !older.contains(&parent.sha));
    in_order(
        newest.flat_map(|parent| parent.file.kept.clone()).collect(),
        files,
    )
}

/// The files both sides started from. With several versions to start from,
/// only what all of them held is known to be the file before: nobody took out
/// a file, or a line, that only some had.
fn files_before(bases: Vec<SkillTexts>) -> SkillTexts {
    let mut bases = bases.into_iter();
    let mut before = bases.next().unwrap_or_default();
    for also in bases {
        before.retain(|path, text| also.get(path) == Some(text));
    }
    before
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
                let both = was.and_then(|was| merge3(was, new, old));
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

/// The person said which text of `file` stays: the library no longer keeps
/// the `shown` ones, on any computer. A text that came since is kept until
/// they saw it too. When the one in use is not the one they chose, save the
/// skill with theirs first, the way any change to a skill is saved.
pub async fn settle(
    settings_path: &Path,
    skill: &str,
    file: &str,
    shown: &[String],
) -> Result<(), WenlanError> {
    let Some((settings, folder)) = library(settings_path)? else {
        return Ok(());
    };
    let (skill, file, shown) = (skill.to_owned(), file.to_owned(), shown.to_vec());
    in_background(move || settle_in(&settings, &folder, &skill, &file, &shown)).await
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
        let version = &head.winner.file;
        let files: SkillTexts = serde_json::from_str(&version.text).unwrap_or_default();
        for kept in &version.kept {
            let computer = computers.iter().find(|one| one.id == kept.from);
            found.push(KeptText {
                skill: skill.clone(),
                file: kept.file.clone(),
                text: kept.text.clone(),
                in_use: files.get(&kept.file).cloned(),
                at: kept.at.clone(),
                computer: computer.map(|one| one.name.clone()),
                this_computer: !kept.from.is_empty() && kept.from == settings.device_id,
            });
        }
    }
    Ok(found)
}

fn settle_in(
    settings: &ShareSettings,
    folder: &Path,
    skill: &str,
    file: &str,
    shown: &[String],
) -> Result<(), WenlanError> {
    let read = read_versions(folder, SKILLS_DIR, a_skill)?;
    if read.unread.contains(skill) {
        return Err(WenlanError::Validation(format!(
            "The library is still arriving on this computer. Try {skill} again in a minute."
        )));
    }
    let versions = read.parts.get(skill).map(Vec::as_slice).unwrap_or_default();
    let Some(head) = head_of(versions) else {
        return Ok(());
    };
    let version = &head.winner.file;
    let mut kept = version.kept.clone();
    kept.retain(|one| one.file != file || !shown.contains(&one.text));
    if kept.len() == version.kept.len() {
        return Ok(());
    }
    let parents = vec![head.winner.sha.clone()];
    let text = version.text.clone();
    write_text(settings, folder, SKILLS_DIR, skill, parents, text, kept).map(|_| ())
}

fn a_skill(id: &str) -> Option<String> {
    skill_name(id).then(|| id.to_owned())
}

#[cfg(test)]
#[path = "skills_test.rs"]
mod tests;
