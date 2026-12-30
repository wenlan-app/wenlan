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
//! A skill is one text to the person, so two edits are never put together:
//! the one that reached the folder last wins. Two that already differed when
//! the computers met both stay, until one of them changes. Taking a skill out here leaves it on the other computers,
//! and it does not come back until it changes there.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::rules::{and_replaced, read_versions, still_there, write_text, RuleVersion};
use super::version::{head_of, is_lost, sha256_hex, SKILLS_DIR};
use super::{share_settings_at, Scope, ShareSettings, LIBRARY_KEY};
use crate::db::MemoryDB;
use crate::error::WenlanError;
use crate::rulesync_skill::skill_name;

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
    /// The versions `there` replaced, when it was written here. Were it lost
    /// before it was sent, as in a power cut, these say what changed here.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    before: Vec<String>,
}

impl Seen {
    /// What was seen before a version that is gone from the folder.
    fn before_it_was_lost(&self, versions: &[RuleVersion]) -> Option<Self> {
        let earlier = still_there(versions, &self.before);
        let last = head_of(&earlier)?.winner;
        Some(Self {
            here: sha256_hex(last.file.text.as_bytes()),
            there: last.sha.clone(),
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
    let name = |id: &str| skill_name(id).then(|| id.to_owned());
    let read = read_versions(folder, SKILLS_DIR, name)?;
    let mut found = Found::default();
    let names: BTreeSet<&String> = mine.travel.keys().chain(read.parts.keys()).collect();
    for name in names {
        if read.unread.contains(name) || mine.stay.contains(name) {
            continue;
        }
        let versions = read.parts.get(name).map(Vec::as_slice).unwrap_or_default();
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
        let lost = before.as_ref().filter(|it| is_lost(versions, &it.there));
        if let Some(earlier) = lost.and_then(|it| it.before_it_was_lost(versions)) {
            before = Some(earlier);
        }
        let changed_here = before.as_ref().is_some_and(|before| before.here != digest);
        let mut replaced = before
            .as_ref()
            .map(|it| it.before.clone())
            .unwrap_or_default();
        let there = match (here, head) {
            // The same on both sides.
            (Some(here), Some((version, files))) if *here == files => {
                if before.is_some_and(|before| before.there != version.sha) {
                    found.settled.push(name.clone());
                }
                version.sha.clone()
            }
            // Taken out here: that is all the person said.
            (None, None) => continue,
            (Some(here), head) if head.is_none() || changed_here => {
                let parents = versions_replaced(versions);
                replaced = and_replaced(versions, &parents);
                let text = serde_json::to_string(here)?;
                match write_text(settings, folder, SKILLS_DIR, name, parents, text)? {
                    Some(sha) => sha,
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
        if let Some(version) = versions.iter().find(|version| version.sha == there) {
            replaced = and_replaced(versions, &version.file.parents);
        }
        seen.insert(
            name.clone(),
            Seen {
                here: digest,
                there,
                before: replaced,
            },
        );
    }
    Ok(found)
}

/// Every version nothing replaced yet: the one written now replaces them.
fn versions_replaced(versions: &[RuleVersion]) -> Vec<String> {
    head_of(versions)
        .map(|head| head.leaves.iter().map(|leaf| leaf.sha.clone()).collect())
        .unwrap_or_default()
}

#[cfg(test)]
#[path = "skills_test.rs"]
mod tests;
