// SPDX-License-Identifier: Apache-2.0
//! In a whole library the rules for every AI tool, and each tool's own, are
//! files in `rules` that an edit counts in (UX-ANYWHERE-25):
//! `Every AI tool.md`, and `Only Codex.md` for a tool that has some. Without
//! such a library nothing here reads or writes anything.
//!
//! Wenlan remembers each file as it last stood there, so it can tell an edit
//! from text of its own that is older. An edit goes the way a change from
//! another computer does ([`super::library`]): into Wenlan's copy, a history
//! version and each tool's file. Nobody can see who typed it, so its lines
//! name no author.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use wenlan_core::shared_space::merge::merge3_rules;
use wenlan_core::shared_space::rules::{Part, Texts};
use wenlan_types::personal_rules::keeps_places;

use super::library::{rules_here, Tried};
use super::*;

/// The files as they last stood there, in the rules setup folder.
const LAST: &str = "rule-files.json";
/// An editor may still be writing a file that changed just now.
const QUIET: Duration = Duration::from_secs(5);

static TRIED: Tried = Tried::new();

/// The files whose edit Wenlan could not take in, as the last round left them.
static LEFT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// What the Rules page says about them.
pub(in crate::rulesync_routes) fn left_notes() -> Vec<String> {
    let left = LEFT.lock().unwrap_or_else(|error| error.into_inner());
    left.iter().map(|name| left_note(name)).collect()
}

fn left_note(name: &str) -> String {
    format!(
        "The edit in `rules/{name}` is not in Wenlan yet, and the file stays as it is. Either the same lines were changed in Wenlan too, or it holds something like a key, or a tool's rule file waits for your review. Empty the file to get Wenlan's text back."
    )
}

/// The rules that have a file, with its name.
fn files() -> impl Iterator<Item = (PersonalRuleLayer, String)> {
    let shared = (PersonalRuleLayer::Shared, "Every AI tool.md".to_owned());
    let tools = PERSONAL_TARGETS.iter().map(|target| {
        (
            PersonalRuleLayer::Tool {
                tool: target.id.to_owned(),
            },
            format!("Only {}.md", target.tool.display_name()),
        )
    });
    std::iter::once(shared).chain(tools)
}

/// Line endings and blank lines at the end are not an edit.
fn plain(text: &str) -> String {
    match text.replace("\r\n", "\n").trim_end() {
        "" => String::new(),
        text => format!("{text}\n"),
    }
}

#[derive(Debug, PartialEq)]
enum Step {
    Nothing,
    Write(String),
    /// Wenlan has no such rules any more, and the file is as it was written.
    Remove,
    Take(String),
    /// The same lines were changed in the file and in Wenlan.
    Unclear,
}

/// What to do with a file, from the rules in Wenlan, the file, and the file
/// as it last stood there. A file that is gone or empty removes no rule. One
/// Wenlan has no record of may be an old copy, so it is never guessed about.
fn step(mine: &str, file: &str, last: Option<&str>) -> Step {
    let (mine, file) = (plain(mine), plain(file));
    let known = last.is_some();
    let last = plain(last.unwrap_or_default());
    if file == mine {
        Step::Nothing
    } else if file.is_empty() {
        Step::Write(mine)
    } else if file == last {
        if mine.is_empty() {
            Step::Remove
        } else {
            Step::Write(mine)
        }
    } else if mine == last {
        Step::Take(file)
    } else if !known {
        Step::Unclear
    } else {
        let placed = |merged: &String| keeps_places(&mine, merged) && keeps_places(&file, merged);
        match merge3_rules(&last, &mine, &file).filter(placed) {
            Some(merged) if merged == mine => Step::Write(mine),
            Some(merged) => Step::Take(merged),
            None => Step::Unclear,
        }
    }
}

/// The rules and the files in `library` put in step. Answers with the files
/// that stay as they are because Wenlan could not take their edit in.
pub(super) fn put_in_step(
    setup: &Setup,
    library: &Path,
    quiet: Duration,
    generated: &crate::skill_grow::ToolFileLines,
    render: &impl Fn(&str, &str) -> Result<SkillFiles>,
) -> Result<Vec<String>> {
    // `None` while a change to the rules is not finished.
    let Some(seen) = rules_here(setup)? else {
        return Ok(Vec::new());
    };
    let none = Texts::new();
    let (mine, kept) = (seen.0.as_ref().unwrap_or(&none), &seen.1);
    let root = FileRoot::open(library).context("open the library")?;
    let data = setup.data_files()?.with_private_directories();
    let stored = data.read(Path::new(LAST), false)?;
    // Without this record every file that differs is unclear, and stays.
    let before: BTreeMap<String, String> = match &stored {
        Snapshot::Absent => BTreeMap::new(),
        stored => serde_json::from_str(raw_text(stored)?).unwrap_or_default(),
    };
    let mut last = before.clone();
    let mut left = Vec::new();
    let mut take = Texts::new();
    let mut taken = BTreeMap::new();
    for (layer, name) in files() {
        let part = Part::Layer(layer);
        if kept.contains(&part) {
            continue;
        }
        let path = Path::new("rules").join(&name);
        // A link, a folder or a file that is not text stays what it is.
        let read = root.read(&path, false).map_err(anyhow::Error::from);
        let Ok((live, file)) = read.and_then(|live| {
            let file = match &live {
                Snapshot::Absent => String::new(),
                live => raw_text(live)?.to_owned(),
            };
            Ok((live, file))
        }) else {
            left.push(name);
            continue;
        };
        let here = mine.get(&part).map_or("", String::as_str);
        let was = last.get(&name).map(String::as_str);
        let desired = match step(here, &file, was) {
            Step::Nothing => {
                last.insert(name, plain(&file));
                continue;
            }
            Step::Unclear => {
                left.push(name);
                continue;
            }
            Step::Take(text) => {
                if root.left_alone_for([&path], quiet) {
                    take.insert(part, text);
                    taken.insert(name, plain(&file));
                }
                continue;
            }
            Step::Write(text) => text,
            Step::Remove => String::new(),
        };
        let snapshot = if desired.is_empty() {
            Snapshot::Absent
        } else {
            with_bytes(&live, desired.clone().into_bytes())
        };
        // Changed since it was read: the next round looks again.
        if root.apply(&path, &live, &snapshot, false)? == ApplyOutcome::Applied {
            last.insert(name, desired);
        }
    }
    if !take.is_empty() && !TRIED.too_soon(&take) {
        let result = setup.take_library_rules(take.clone(), &seen, generated, render);
        TRIED.note(take.clone(), result.is_err());
        if let Err(error) = result {
            // The reason can hold a line of the rules.
            tracing::warn!("[rules] an edit in a rule file could not be taken in yet");
            tracing::debug!("[rules] {error:#}");
        } else if rules_here(setup)?.is_some_and(|now| {
            let now = now.0.unwrap_or_default();
            take.iter()
                .all(|(part, text)| now.get(part).is_some_and(|here| plain(here) == *text))
        }) {
            last.append(&mut taken);
        }
    }
    left.extend(taken.into_keys());
    last.retain(|_, text| !text.is_empty());
    if last != before {
        let next = with_bytes(&stored, serde_json::to_vec(&last)?);
        data.apply(Path::new(LAST), &stored, &next, false)?;
    }
    Ok(left)
}

/// One round of the daemon.
pub(in crate::rulesync_routes) async fn files_tick(generated: crate::skill_grow::ToolFileLines) {
    // A step already changing the rules goes first.
    let Ok(_serial) = crate::skill_grow::SKILLS_MUTATION_LOCK.try_lock() else {
        return;
    };
    let round = tokio::task::spawn_blocking(move || {
        let pages = wenlan_core::config::load_config().knowledge_path_or_default();
        let Some(library) = wenlan_core::export::knowledge::library_folder(&pages)? else {
            return Ok(Vec::new());
        };
        let setup = rendering_setup()?;
        if setup.load_if_present()?.is_none() {
            return Ok(Vec::new());
        }
        let session = RenderSession::new(&setup.binary);
        put_in_step(&setup, &library, QUIET, &generated, &|tool, text| {
            setup.render_member_rule(&session, tool, text)
        })
    });
    match round.await {
        Ok(Ok(left)) => {
            let mut before = LEFT.lock().unwrap_or_else(|error| error.into_inner());
            if *before != left && !left.is_empty() {
                tracing::warn!("[rules] these files in the library's rules folder stay as they are, Wenlan could not take their edit in: {left:?}");
            }
            *before = left;
        }
        // The next round looks again. The reason can hold a line of a rule.
        Ok(Err(error)) => tracing::debug!("[rules] the rule files wait: {error:#}"),
        Err(error) => tracing::warn!("[rules] the rule files wait: {error}"),
    }
}
