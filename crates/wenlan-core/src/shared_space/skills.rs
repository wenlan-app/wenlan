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
//! newest stays the file and the other goes beside it, so nothing is dropped.
//! Two skills that already differed when the computers met both stay, until
//! one of them changes. Taking a skill out here leaves it on the other
//! computers, and it does not come back until it changes there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::merge::merge3;
use super::rules::{
    and_replaced, has_hidden_character, read_versions, still_there, that_joins, write_text,
    RuleVersion, Written, MAX_BYTES,
};
use super::version::{head_of, is_lost, sha256_hex, write_version_under, SKILLS_DIR};
use super::{common_base, common_bases, share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use wenlan_types::rulesync_skill::{
    MAX_SAVED_SKILL_BYTES, MAX_SAVED_SKILL_FILES, MAX_SAVED_SKILL_FILE_BYTES,
};
use wenlan_types::shared_space::{NotSynced, NotSyncedKind, NotSyncedWhy};

use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::rulesync_skill::{preview, skill_name, SkillFiles};
use crate::skill_registry::PREVIEW_CHARS;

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
    /// Skills whose edits on two computers do not fit in one: the newest is
    /// used, and the other waits in the folder until they do.
    apart: Vec<String>,
}

/// Put the skills here into the library folder where they changed, and answer
/// with what changed there.
pub async fn exchange(
    db: &MemoryDB,
    settings_path: &Path,
    mine: &Mine,
) -> Result<Found, WenlanError> {
    let Some(settings) = share_settings_at(settings_path, &Scope::Library)? else {
        return Ok(Found::default());
    };
    let folder = super::library::engine_folder(Path::new(&settings.folder));
    if settings.read_only || !matches!(super::read_space_file(&folder), Ok(Some(_))) {
        return Ok(Found::default());
    }
    super::forget_held_of_other_folder(db, &seen_key(), &folder).await?;
    let mut seen = load(db).await?;
    let before = seen.clone();
    let mut not_synced = mine.not_synced.clone();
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
    let found = found?;
    not_synced.extend(found.apart.iter().map(|name| NotSynced {
        kind: NotSyncedKind::Skill,
        name: name.clone(),
        why: NotSyncedWhy::DoesNotFit,
    }));
    super::say_not_synced(settings_path, "skills", not_synced);
    Ok(found)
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
    let name = |id: &str| skill_name(id).then(|| id.to_owned());
    let mut read = read_versions(folder, SKILLS_DIR, name)?;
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
        } else if edits_apart(&versions) {
            found.apart.push(name.clone());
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
                match write_text(settings, folder, SKILLS_DIR, name, parents, text)? {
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
        let one = edits.iter().all(|leaf| leaf.file.text == first.file.text);
        (!one).then(|| join(name, versions, &edits)).flatten()
    })
}

/// Whether edits made at the same time are still two.
fn edits_apart(versions: &[RuleVersion]) -> bool {
    let leaves = head_of(versions).map(|head| head.leaves);
    let leaves = leaves.unwrap_or_default();
    leaves.iter().any(|one| {
        leaves.iter().any(|other| {
            one.file.text != other.file.text && common_base(versions, one, other).is_some()
        })
    })
}

fn join(name: &str, versions: &[RuleVersion], edits: &[&RuleVersion]) -> Option<Written> {
    let files = |version: &RuleVersion| -> Option<SkillTexts> {
        serde_json::from_str(&version.file.text).ok()
    };
    let (newest, others) = edits.split_first()?;
    let mut all = files(newest)?;
    for other in others {
        let bases = common_bases(versions, newest, other).into_iter();
        let bases: Vec<SkillTexts> = bases.map(files).collect::<Option<_>>()?;
        let other = files(other)?;
        all = joined(&files_before(&bases, &all, &other), &all, &other);
    }
    let text = serde_json::to_string(&all).ok()?;
    let files = all
        .into_iter()
        .map(|(path, text)| (path.into(), text.into_bytes()));
    preview(name, &files.collect()).ok()?;
    (text.len() <= MAX_BYTES).then(|| that_joins(edits, text))
}

/// The files both sides started from. With several versions to start from,
/// only what all of them held is known to be the file before: nobody took out
/// one that only some had. A text both sides changed may still be told from one.
fn files_before(bases: &[SkillTexts], newest: &SkillTexts, other: &SkillTexts) -> SkillTexts {
    let mut before = SkillTexts::new();
    for (path, text) in bases.iter().flatten() {
        let all = bases.iter().all(|base| base.get(path) == Some(text));
        let from_this = || {
            let (new, old) = (newest.get(path)?, other.get(path)?);
            (new != text && old != text).then(|| merge3(text, new, old))?
        };
        if all || from_this().is_some() {
            before.entry(path.clone()).or_insert_with(|| text.clone());
        }
    }
    before
}

/// `newest` and `other`, both edits of `base`, as one skill.
fn joined(base: &SkillTexts, newest: &SkillTexts, other: &SkillTexts) -> SkillTexts {
    let mut all = SkillTexts::new();
    let paths: BTreeSet<&String> = newest.keys().chain(other.keys()).collect();
    for path in paths {
        let was = base.get(path);
        let (new, old) = (newest.get(path), other.get(path));
        let (stays, beside) = match (new, old) {
            _ if new == old || old == was => (new, None),
            _ if new == was => (old, None),
            // A file one side took out and the other changed stays.
            (Some(new), Some(old)) => {
                match merge3(was.map_or("", String::as_str), new, old).filter(|_| was.is_some()) {
                    Some(both) => {
                        all.insert(path.clone(), both);
                        continue;
                    }
                    None => (Some(new), Some(old)),
                }
            }
            _ => (new.or(old), None),
        };
        if let Some(text) = stays {
            all.insert(path.clone(), text.clone());
        }
        if let Some(text) = beside {
            let taken = |name: &String| {
                let held = [newest.get(name), other.get(name)];
                held.into_iter().flatten().any(|held| held != text)
            };
            all.insert(beside_name(path, text, taken), text.clone());
        }
    }
    all
}

/// `SKILL.md` to `SKILL-other-version-1a2b3c.md`. The end comes from the text,
/// so every computer gives the same name.
fn beside_name(path: &str, text: &str, taken: impl Fn(&String) -> bool) -> String {
    let name = path.rfind('/').map_or(0, |at| at + 1);
    let dot = path[name..].rfind('.').filter(|at| *at > 0);
    let (stem, ending) = path.split_at(dot.map_or(path.len(), |at| name + at));
    let mut sha = sha256_hex(text.as_bytes());
    loop {
        let beside = format!("{stem}-other-version-{}{ending}", &sha[..6]);
        if !taken(&beside) {
            return beside;
        }
        sha = sha256_hex(sha.as_bytes());
    }
}

#[cfg(test)]
#[path = "skills_test.rs"]
mod tests;
