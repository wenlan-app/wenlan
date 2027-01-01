// SPDX-License-Identifier: Apache-2.0
//! Native files scoped to a checkout that belongs to the member's team.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{bail, ensure, Context, Result};
use wenlan_core::rulesync_team::TeamRuleLayer;
use wenlan_types::rulesync::{RulesSetupCode as Code, RulesSyncReport};

use crate::{
    rulesync_apply::{ApplyOutcome, FileRoot, Snapshot},
    rulesync_layers::{self, ProposalReceipts, SharedReview},
    rulesync_routes::{text, with_bytes, Setup},
    rulesync_shared_answers,
};

const START: &str = "<!-- WENLAN CHECKOUT RULES -->\n";
const END: &str = "<!-- END WENLAN CHECKOUT RULES -->\n";
const PROJECT_START: &str = "<!-- WENLAN PROJECT RULES -->\n";
const PROJECT_END: &str = "<!-- END WENLAN PROJECT RULES -->\n";
const CODEX_HEADER: &str =
    "# Written by Wenlan. Team rules for this repository; Wenlan rewrites this file.\n";
const EXCLUDE_START: &str = "# Wenlan local rule files\n";
const EXCLUDE_END: &str = "# End Wenlan local rule files\n";

fn command(repo: &Path, args: &[&str]) -> Result<std::process::Output> {
    let output = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env("GIT_TERMINAL_PROMPT", "0")
        .output()?;
    Ok(output)
}

fn managed_span(source: &str) -> Result<Option<std::ops::Range<usize>>> {
    let (start, end, start_prefix) = (START, END, "<!-- WENLAN CHECKOUT RULES");
    let crlf_start = start.replace('\n', "\r\n");
    let crlf_end = end.replace('\n', "\r\n");
    let (start_marker, end_marker) = if source.contains(&crlf_start) {
        (crlf_start.as_str(), crlf_end.as_str())
    } else {
        (start, end)
    };
    let Some(start) = source.find(start_marker) else {
        ensure!(
            !source.contains(start_prefix) && !source.contains(end) && !source.contains(&crlf_end),
            "checkout rule markers changed"
        );
        return Ok(None);
    };
    ensure!(
        source.matches(start_marker).count() == 1,
        "checkout rule markers changed"
    );
    let end = source[start + start_marker.len()..]
        .find(end_marker)
        .map(|offset| start + start_marker.len() + offset + end_marker.len())
        .context("checkout rule markers changed")?;
    ensure!(
        !source[end..].contains(end_marker),
        "checkout rule markers changed"
    );
    Ok(Some(start..end))
}

/// The team's rules for this checkout: each project's open rules, then the
/// rules the team locked, last (UX-SKILL-9, UX-RULE-SHARE-9).
fn local_text(project: &[TeamRuleLayer]) -> Result<String> {
    rulesync_layers::checkout_text("Project", project)
}

/// `after` (a checkout file's team rules as found) with the team's locked
/// blocks put back as `before` (as Wenlan last wrote them) has them, and
/// the Space and team a locked block that changed comes from, to name in
/// the sync's note. `None` when no locked block changed or the markers
/// cannot be read.
pub(crate) fn put_back_locked(
    before: &str,
    after: &str,
    project: &[TeamRuleLayer],
) -> Option<(String, (String, String))> {
    let keys = rulesync_layers::locked_keys(project).ok()?;
    let mut fixed = rulesync_layers::restore_blocks(before, after, &keys).ok()?;
    if fixed == after {
        return None;
    }
    // Put back only into sections Wenlan can still read as it wrote them;
    // any other damage is left for the usual note.
    let other_edits = rulesync_layers::edits(before, &fixed).ok()?;
    if other_edits.is_empty()
        && rulesync_layers::only_personal(before).ok()?
            == rulesync_layers::only_personal(&fixed).ok()?
    {
        // Only the locked rules changed: the file goes back as written.
        fixed = before.to_owned();
    }
    let (old, new) = (
        rulesync_layers::blocks(before).ok()?,
        rulesync_layers::blocks(after).ok()?,
    );
    let layer = project.iter().find(|layer| {
        rulesync_layers::locked_key(layer).is_ok_and(|key| {
            old.get(key.as_str())
                .map(|block| &before[block_range(block)])
                != new
                    .get(key.as_str())
                    .map(|block| &after[block_range(block)])
        })
    });
    let space = layer
        .and_then(|layer| layer.project.as_ref())
        .map(|project| project.space.clone())
        .unwrap_or_default();
    // A team the server never named is "Team" in its layer: no name to give.
    let team = layer
        .map(|layer| layer.name.clone())
        .filter(|name| name != "Team")
        .unwrap_or_default();
    Some((fixed, (space, team)))
}

fn block_range(block: &rulesync_layers::Block<'_>) -> std::ops::Range<usize> {
    block.range()
}

/// The reason to show when an edit was not offered because of the team's
/// locked rules; `None` for any other failure, which keeps its own note.
fn lock_refusal(error: &anyhow::Error) -> Option<String> {
    let text = error.to_string();
    [
        rulesync_layers::LOCKED_EDIT_REFUSED,
        rulesync_layers::LOCKS_CHANGED_SINCE_WRITTEN,
    ]
    .contains(&text.as_str())
    .then_some(text)
}

/// The note when Wenlan put the team's locked rules in a checkout file
/// back: a note, not a blocked item, since nothing is left to do.
pub(crate) fn put_back_note(
    result: &mut RulesSyncReport,
    file: &str,
    (space, team): &(String, String),
) {
    let quoted = |text: &str| {
        if text.is_empty() || text.contains(char::is_whitespace) {
            format!("\"{}\"", text.replace('"', "\\\""))
        } else {
            text.to_owned()
        }
    };
    let team = if team.is_empty() {
        String::new()
    } else {
        format!(" --team {}", quoted(team))
    };
    rulesync_layers::report_locked_put_back(
        result,
        &format!(
            "Wenlan put the team's locked rules in {file} back. To change one, offer a change: wenlan team rules offer --space {}{team} FILE",
            quoted(space),
        ),
    );
}

fn codex_instructions(source: &str) -> Result<String> {
    let value: toml::Value = toml::from_str(source)?;
    Ok(value
        .get("developer_instructions")
        .and_then(toml::Value::as_str)
        .context("Codex checkout instructions changed")?
        .to_owned())
}

// Use one TOML basic-string form so the managed value always has a known span.
fn codex_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn codex_unmanaged_changed(current: &str, recorded: &str) -> bool {
    let outside = |source: &str| -> Option<String> {
        let range = codex_value_range(source).ok()?;
        let mut outside = source.to_owned();
        outside.replace_range(range, "<Wenlan instructions>");
        Some(outside)
    };
    outside(current).is_none_or(|value| Some(value) != outside(recorded))
}

fn codex_value_range(source: &str) -> Result<std::ops::Range<usize>> {
    let original: toml::Value = toml::from_str(source)?;
    original
        .get("developer_instructions")
        .and_then(toml::Value::as_str)
        .context("Codex checkout instructions changed")?;
    // The key text can also appear inside a rule, so try each place it starts
    // a line and keep the one that proves to be the real top-level key.
    let prefix = "developer_instructions = ";
    let mut found = None;
    for (at, _) in source.match_indices(prefix) {
        if at != 0 && source.as_bytes()[at - 1] != b'\n' {
            continue;
        }
        if let Ok(range) = codex_value_range_at(source, &original, at + prefix.len()) {
            ensure!(
                found.is_none(),
                "Codex instruction key appears more than once"
            );
            found = Some(range);
        }
    }
    found.context("Codex instruction key changed")
}

fn codex_value_range_at(
    source: &str,
    original: &toml::Value,
    start: usize,
) -> Result<std::ops::Range<usize>> {
    let rest = &source[start..];
    let end = if let Some(after_open) = rest.strip_prefix("\"\"\"") {
        start
            + 3
            + after_open
                .find("\n\"\"\"")
                .context("Codex instruction format changed")?
            + 4
    } else {
        ensure!(rest.starts_with('"'), "Codex instruction format changed");
        let mut escaped = false;
        let mut end = None;
        for (offset, byte) in rest.bytes().enumerate().skip(1) {
            if escaped {
                escaped = false;
                continue;
            }
            if byte == b'\\' {
                escaped = true;
                continue;
            }
            if byte == b'"' {
                end = Some(start + offset + 1);
                break;
            }
        }
        end.context("Codex instruction format changed")?
    };
    // Prove the range is the real top-level key: emptying it must change
    // nothing else in the parsed file.
    let mut changed_source = source.to_owned();
    changed_source.replace_range(start..end, "\"\"");
    let changed: toml::Value = toml::from_str(&changed_source)
        .context("Codex instruction range is not the managed key")?;
    let mut expected = original.clone();
    expected
        .as_table_mut()
        .context("Codex config is not a table")?
        .insert(
            "developer_instructions".into(),
            toml::Value::String(String::new()),
        );
    ensure!(
        changed == expected,
        "Codex instruction range is not the managed key"
    );
    Ok(start..end)
}

fn remove_codex_instructions(source: &str) -> Result<String> {
    let range = codex_value_range(source)?;
    let start = range.start - "developer_instructions = ".len();
    let end = range.end;
    let mut next = source.to_owned();
    next.replace_range(
        start..end + usize::from(source.as_bytes().get(end) == Some(&b'\n')),
        "",
    );
    Ok(next)
}

fn replace_codex_instructions(source: &str, replacement: &str) -> Result<String> {
    let range = codex_value_range(source)?;
    let mut next = source.to_owned();
    next.replace_range(range, &codex_string(replacement));
    Ok(next)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn prune_inaccessible(
    setup: &Setup,
    repo: &Path,
    key: &str,
    authorized: &BTreeMap<String, &TeamRuleLayer>,
    claude_record: &mut Option<String>,
    codex_record: &mut Option<String>,
    receipts: &mut BTreeMap<PathBuf, ProposalReceipts>,
    result: &mut RulesSyncReport,
) -> Result<()> {
    // A block of a layer still received is not revoked, also when the team
    // locked or unlocked some of its rules since (UX-RULE-SHARE-9).
    let keys = rulesync_layers::accessible_keys(authorized.values().copied())?;
    let root = checkout_root(repo)?;
    for name in ["CLAUDE.local.md", ".codex/config.toml"] {
        let record = if name == "CLAUDE.local.md" {
            &mut *claude_record
        } else {
            &mut *codex_record
        };
        let Some(prior) = record.as_deref() else {
            continue;
        };
        let old_rules = if name == "CLAUDE.local.md" {
            prior.to_owned()
        } else {
            codex_instructions(prior)?
        };
        let old_blocks = rulesync_layers::blocks(&old_rules)?;
        if old_blocks.keys().all(|key| keys.contains(*key)) {
            continue;
        }
        if tracked(repo, name)? {
            result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{} because Git tracks that file; untrack it and sync again.", repo.display(), name));
            continue;
        }
        let path = Path::new(name);
        let current = match root.read(path, false) {
            Ok(value) => value,
            Err(_) => {
                result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{} because it could not be read; repair that file and sync again.", repo.display(), name));
                continue;
            }
        };
        let current_text = match text(&current) {
            Ok(value) => value,
            Err(_) => {
                result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{} because it could not be read as text; repair that file and sync again.", repo.display(), name));
                continue;
            }
        };
        if name == ".codex/config.toml"
            && (!current_text.starts_with(CODEX_HEADER) || tracked(repo, name)?)
        {
            result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{}; remove their developer_instructions after saving your settings.", repo.display(), name));
            continue;
        }
        let current_rules = if name == "CLAUDE.local.md" {
            match managed_span(current_text) {
                Ok(Some(span)) => current_text[span].to_owned(),
                _ => {
                    result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{} because its markers changed; repair that file and sync again.", repo.display(), name));
                    continue;
                }
            }
        } else {
            match codex_instructions(current_text) {
                Ok(value) => value,
                Err(_) => {
                    result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{}; repair the instructions and sync again.", repo.display(), name));
                    continue;
                }
            }
        };
        let current_blocks = match rulesync_layers::blocks(&current_rules) {
            Ok(blocks) => blocks,
            Err(_) => {
                result.block(Code::CheckoutNeedsReview, format!("The revoked team rules are still in {}/{}; repair the section markers and sync again.", repo.display(), name));
                continue;
            }
        };
        let changed_revoked = old_blocks.iter().any(|(key, block)| {
            !keys.contains(*key)
                && current_blocks
                    .get(key)
                    .is_some_and(|current| current.body != block.body)
        });
        let copy = if changed_revoked {
            Some(keep_revoked_copy(setup, key, name, current_text)?)
        } else {
            None
        };
        let kept = rulesync_layers::remove_inaccessible(&current_rules, &keys)?;
        let next = if name == "CLAUDE.local.md" {
            let span = managed_span(current_text)?.context("missing checkout block")?;
            let mut next = current_text.to_owned();
            next.replace_range(span, &kept);
            next
        } else {
            replace_codex_instructions(current_text, &kept)?
        };
        write(&root, path, &current, Some(&next))?;
        let approved = rulesync_layers::remove_inaccessible(&old_rules, &keys)?;
        *record = Some(if name == "CLAUDE.local.md" {
            approved
        } else {
            replace_codex_instructions(prior, &approved)?
        });
        if let Some(receipts) = receipts.get_mut(&alias(key, name)) {
            receipts.retain(|layer_key, _| keys.contains(layer_key));
        }
        if let Some(copy) = copy {
            result.block(
                Code::CheckoutNeedsReview,
                format!(
                    "Revoked team rules were removed from {}/{}; your edited text is in {}.",
                    repo.display(),
                    name,
                    copy.display()
                ),
            );
        }
    }
    let mut answers = rulesync_shared_answers::read(&setup.data)?;
    answers.waiting.retain(|_, edit| {
        if wenlan_core::rulesync_personal::fingerprint(&edit.layer_id)
            .is_ok_and(|layer_key| !keys.contains(&layer_key))
        {
            edit.files.retain(|file| {
                file != &alias(key, "CLAUDE.local.md").display().to_string()
                    && file != &alias(key, ".codex/config.toml").display().to_string()
            });
        }
        !edit.files.is_empty()
    });
    rulesync_shared_answers::save(&setup.data, &answers)?;
    Ok(())
}

fn keep_revoked_copy(setup: &Setup, key: &str, name: &str, content: &str) -> Result<PathBuf> {
    let digest = wenlan_core::rulesync_personal::fingerprint(&(key, name, content))?;
    let safe_name = name.replace('/', "-");
    let relative = PathBuf::from(format!(
        "checkouts/revoked-local-{key}-{safe_name}-{digest}.txt"
    ));
    let root = setup.data_files()?;
    let seen = root.read(&relative, false)?;
    let desired = Snapshot::file(content.as_bytes().to_vec());
    ensure!(
        seen == Snapshot::Absent || seen == desired,
        "revoked rule copy changed"
    );
    if seen == Snapshot::Absent {
        ensure!(
            root.apply(&relative, &seen, &desired, false)? == ApplyOutcome::Applied,
            "revoked rule copy changed during save"
        );
    }
    Ok(setup.data.join(relative))
}

#[allow(clippy::too_many_arguments)]
fn revoke(
    setup: &Setup,
    repo: &Path,
    key: &str,
    claude_record: &mut Option<String>,
    codex_record: &mut Option<String>,
    codex_dir_created: &mut bool,
    receipts: &mut BTreeMap<PathBuf, ProposalReceipts>,
    result: &mut RulesSyncReport,
) -> Result<()> {
    let root = checkout_root(repo)?;
    let mut removed = Vec::new();
    let claude_path = Path::new("CLAUDE.local.md");
    let current = match root.read(claude_path, false) {
        Ok(value) => Some(value),
        Err(_) => {
            result.block(Code::CheckoutNeedsReview, format!("The team rules are still in {}/CLAUDE.local.md because it could not be read; repair that file and sync again.", repo.display()));
            None
        }
    };
    if let Some(current) = current {
        if let Snapshot::File { .. } = current {
            let content = match text(&current) {
                Ok(value) => Some(value),
                Err(_) => {
                    result.block(Code::CheckoutNeedsReview, format!("The team rules are still in {}/CLAUDE.local.md because it could not be read as text; repair that file and sync again.", repo.display()));
                    None
                }
            };
            if let Some(content) = content {
                let span = match managed_span(content) {
                    Ok(None) => {
                        // The person took the block out already.
                        *claude_record = None;
                        receipts.remove(&alias(key, "CLAUDE.local.md"));
                        None
                    }
                    Ok(span) => span,
                    Err(_) => {
                        result.block(Code::CheckoutNeedsReview, format!("The team rules are still in {}/CLAUDE.local.md because its markers changed; repair or remove the Wenlan block.", repo.display()));
                        None
                    }
                };
                if let Some(span) = span {
                    if tracked(repo, "CLAUDE.local.md")? {
                        result.block(Code::CheckoutNeedsReview, format!("The team rules are still in {}/CLAUDE.local.md because Git tracks that file; untrack it and sync again.", repo.display()));
                    } else if let Some(prior) = claude_record.as_deref() {
                        if &content[span.clone()] != prior {
                            let copy = keep_revoked_copy(setup, key, "CLAUDE.local.md", content)?;
                            removed.push(copy);
                        }
                        let mut next = content.to_owned();
                        next.replace_range(span, "");
                        write(
                            &root,
                            claude_path,
                            &current,
                            (!next.is_empty()).then_some(&next),
                        )?;
                        *claude_record = None;
                        receipts.remove(&alias(key, "CLAUDE.local.md"));
                    }
                }
            }
        } else if current == Snapshot::Absent {
            *claude_record = None;
        }
    }
    let codex_path = Path::new(".codex/config.toml");
    let current = root.read(codex_path, false)?;
    if let Snapshot::File { .. } = current {
        let content = text(&current)?;
        if let Some(prior) = codex_record.as_deref() {
            if content.starts_with(CODEX_HEADER) && !tracked(repo, ".codex/config.toml")? {
                if let Ok(next) = remove_codex_instructions(content) {
                    if codex_instructions(content)? != codex_instructions(prior)? {
                        let copy = keep_revoked_copy(setup, key, ".codex/config.toml", content)?;
                        removed.push(copy);
                    }
                    write(
                        &root,
                        codex_path,
                        &current,
                        (next != CODEX_HEADER && !next.is_empty()).then_some(next.as_str()),
                    )?;
                    *codex_record = None;
                    receipts.remove(&alias(key, ".codex/config.toml"));
                    let directory = repo.join(".codex");
                    if *codex_dir_created && fs::read_dir(&directory)?.next().is_none() {
                        fs::remove_dir(directory)?;
                        *codex_dir_created = false;
                    }
                } else {
                    result.block(Code::CheckoutNeedsReview, format!("The team rules are still in {}/.codex/config.toml because its instructions could not be parsed; remove the developer_instructions key after saving your settings.", repo.display()));
                }
            } else {
                result.block(Code::CheckoutNeedsReview, format!("The team rules are still in {}/.codex/config.toml because it is tracked or no longer Wenlan's file; remove the developer_instructions key after saving your settings.", repo.display()));
            }
        }
    } else if current == Snapshot::Absent {
        *codex_record = None;
    }
    let mut answers = rulesync_shared_answers::read(&setup.data)?;
    answers.waiting.retain(|_, edit| {
        edit.files.retain(|file| {
            file != &alias(key, "CLAUDE.local.md").display().to_string()
                && file != &alias(key, ".codex/config.toml").display().to_string()
        });
        !edit.files.is_empty()
    });
    rulesync_shared_answers::save(&setup.data, &answers)?;
    if !removed.is_empty() {
        result.block(
            Code::CheckoutNeedsReview,
            format!(
                "Team rules were removed from {}. A copy of your edits is in {}.",
                repo.display(),
                removed
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(" and ")
            ),
        );
    }
    update_exclude(repo, claude_record.is_some(), codex_record.is_some())?;
    Ok(())
}

/// Carry a pending edit onto the current approved rendering, including newly
/// approved sections in the same file. The approved rendering stays the
/// baseline; the person's changed body remains a waiting edit.
#[allow(clippy::too_many_arguments)]
fn rebase_waiting_local(
    setup: &Setup,
    root: &FileRoot,
    codex_home: &Path,
    repo: &Path,
    key: &str,
    expected: &str,
    authorized: &BTreeMap<String, &TeamRuleLayer>,
    claude_record: &mut Option<String>,
    codex_record: &mut Option<String>,
    claude_safe: bool,
    codex_safe: bool,
) -> Result<()> {
    let mut answers = rulesync_shared_answers::read(&setup.data)?;
    for (id, edit) in answers.waiting.clone() {
        let Some(layer) = authorized.values().find(|layer| layer.id == edit.layer_id) else {
            continue;
        };
        let block_key = rulesync_layers::key(layer)?;
        let mut updates = Vec::new();
        for (name, baseline) in [
            ("CLAUDE.local.md", claude_record.as_deref()),
            (".codex/config.toml", codex_record.as_deref()),
        ] {
            if (name == "CLAUDE.local.md" && !claude_safe)
                || (name == ".codex/config.toml" && !codex_safe)
            {
                continue;
            }
            let file = alias(key, name).display().to_string();
            if !edit.files.contains(&file)
                || !rulesync_layers::waiting_in_file(
                    &edit,
                    &file,
                    Path::new(""),
                    &setup.data,
                    &setup.home,
                )
            {
                continue;
            }
            let Some(baseline) = baseline else { continue };
            if name == ".codex/config.toml"
                && (!codex_trusted(codex_home, repo)? || tracked(repo, name)?)
            {
                continue;
            }
            let path = Path::new(name);
            let Ok(current) = root.read(path, false) else {
                continue;
            };
            let Ok(local) = text(&current) else { continue };
            if name == ".codex/config.toml" && codex_unmanaged_changed(local, baseline) {
                continue;
            }
            if name == "CLAUDE.local.md" {
                // Merge in LF, then write back with the file's own line endings.
                let newline = if local.contains("\r\n") { "\r\n" } else { "\n" };
                let (baseline, local) =
                    (baseline.replace("\r\n", "\n"), local.replace("\r\n", "\n"));
                let (Ok(Some(old_span)), Ok(Some(local_span))) =
                    (managed_span(&baseline), managed_span(&local))
                else {
                    continue;
                };
                let approved = format!("{START}{expected}{END}");
                if baseline[old_span.clone()] == approved {
                    continue;
                }
                let Ok((rebased, new_id, (markdown, shown))) = rebase_rules(
                    &baseline[old_span],
                    &local[local_span.clone()],
                    &approved,
                    layer,
                    &block_key,
                ) else {
                    continue;
                };
                let mut next = local;
                next.replace_range(local_span, &rebased);
                updates.push((
                    name,
                    current,
                    next.replace('\n', newline),
                    approved.replace('\n', newline),
                    new_id,
                    (markdown, shown),
                ));
                continue;
            }
            // Owned strings are needed because TOML unescapes the value.
            let old = codex_instructions(baseline)?;
            let mine = codex_instructions(local)?;
            if old == expected {
                continue;
            }
            let Ok((rebased, new_id, (markdown, shown))) =
                rebase_rules(&old, &mine, expected, layer, &block_key)
            else {
                continue;
            };
            let next = format!(
                "{CODEX_HEADER}developer_instructions = {}\n",
                codex_string(&rebased)
            );
            let approved = format!(
                "{CODEX_HEADER}developer_instructions = {}\n",
                codex_string(expected)
            );
            updates.push((name, current, next, approved, new_id, (markdown, shown)));
        }
        if updates.is_empty() {
            continue;
        }
        let (new_id, (markdown, shown)) = (updates[0].4.clone(), updates[0].5.clone());
        ensure!(
            updates
                .iter()
                .all(|update| update.4 == new_id && update.5 .0 == markdown),
            "checkout rule edits disagree across tools"
        );
        let updated_files = updates
            .iter()
            .map(|update| alias(key, update.0).display().to_string())
            .collect::<Vec<_>>();
        for (name, current, next, approved, _, _) in updates {
            write(root, Path::new(name), &current, Some(&next))?;
            if name == "CLAUDE.local.md" {
                *claude_record = Some(approved);
            } else {
                *codex_record = Some(approved);
            }
        }
        answers.waiting.remove(&id);
        let mut remaining = edit.clone();
        remaining.files.retain(|file| !updated_files.contains(file));
        if !remaining.files.is_empty() {
            answers.waiting.insert(id, remaining);
        }
        let mut moved = edit;
        moved.files = updated_files;
        moved.revision = layer.revision.clone();
        moved.markdown = markdown;
        moved.shown = shown;
        if let Some(existing) = answers.waiting.get_mut(&new_id) {
            for file in moved.files {
                if !existing.files.contains(&file) {
                    existing.files.push(file);
                }
            }
        } else {
            answers.waiting.insert(new_id, moved);
        }
        rulesync_shared_answers::save(&setup.data, &answers)?;
    }
    Ok(())
}

fn rebase_rules(
    old: &str,
    mine: &str,
    approved: &str,
    layer: &TeamRuleLayer,
    key: &str,
) -> Result<(String, String, (String, Option<String>))> {
    ensure!(
        rulesync_layers::only_personal(old)? == rulesync_layers::only_personal(mine)?,
        "checkout rule markers changed"
    );
    ensure!(
        rulesync_layers::edits(old, mine)?
            .iter()
            .all(|(changed, _)| *changed == key),
        "another shared section changed while this edit is waiting"
    );
    let old_blocks = rulesync_layers::blocks(old)?;
    let mine_blocks = rulesync_layers::blocks(mine)?;
    let approved_blocks = rulesync_layers::blocks(approved)?;
    let (base, changed, fresh) = (
        old_blocks
            .get(key)
            .context("old shared section is missing")?,
        mine_blocks
            .get(key)
            .context("edited shared section is missing")?,
        approved_blocks
            .get(key)
            .context("new shared section is missing")?,
    );
    let merged =
        wenlan_core::rulesync_personal::merge_rule_text(base.body, changed.body, fresh.body)
            .context(wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_MESSAGE)?;
    let rebased = rulesync_layers::replace_block_body(approved, key, &merged)?;
    let blocks = rulesync_layers::blocks(&rebased)?;
    let changed = blocks.get(key).context("rebased section is missing")?;
    let markdown = rulesync_layers::proposed_markdown(layer, changed)?;
    let shown = rulesync_layers::shown_in_file(layer, changed.body);
    let id =
        wenlan_core::rulesync_personal::fingerprint(&(&layer.id, changed.revision, changed.body))?;
    Ok((rebased, id, (markdown, shown)))
}

fn write(root: &FileRoot, path: &Path, current: &Snapshot, next: Option<&str>) -> Result<bool> {
    let desired = next.map_or(Snapshot::Absent, |value| {
        with_bytes(current, value.as_bytes().to_vec())
    });
    if current == &desired {
        return Ok(false);
    }
    ensure!(
        root.apply(path, current, &desired, false)? == ApplyOutcome::Applied,
        "checkout file changed during sync"
    );
    Ok(true)
}

fn alias(key: &str, file: &str) -> PathBuf {
    PathBuf::from("checkouts")
        .join(key)
        .join("local")
        .join(file)
}

#[allow(clippy::too_many_arguments)]
fn review(
    settings: &Path,
    setup: &Setup,
    key: &str,
    file: &str,
    before: &str,
    after: &str,
    authorized: &BTreeMap<String, &TeamRuleLayer>,
    receipts: &mut BTreeMap<PathBuf, ProposalReceipts>,
) -> Result<SharedReview> {
    let edits = rulesync_layers::edits(before, after)?;
    ensure!(
        !edits.is_empty()
            && rulesync_layers::only_personal(before)? == rulesync_layers::only_personal(after)?,
        "checkout rule markers changed"
    );
    rulesync_layers::ensure_locks_unchanged(before, &edits, authorized)?;
    let path = alias(key, file);
    rulesync_layers::review_edits(
        settings,
        authorized,
        edits,
        receipts.entry(path.clone()).or_default(),
        &path,
        &setup.data,
        &setup.home,
    )
}

fn checkout_root(repo: &Path) -> Result<FileRoot> {
    let mut root = FileRoot::open(repo)?;
    let out = command(repo, &["rev-parse", "--git-dir"])?;
    ensure!(out.status.success(), "cannot find Git directory");
    let value = String::from_utf8(out.stdout)?;
    let git = repo
        .join(value.trim_end_matches(['\r', '\n']))
        .canonicalize()?;
    let checkout = repo.canonicalize()?;
    ensure!(
        !git.starts_with(&checkout) || git.starts_with(checkout.join(".git")),
        "Git directory is exposed in the working tree"
    );
    root.checkout_git_dir = Some(git);
    Ok(root)
}

pub(crate) fn git_common_dir(repo: &Path) -> Result<PathBuf> {
    let out = command(repo, &["rev-parse", "--git-common-dir"])?;
    ensure!(out.status.success(), "cannot find Git common directory");
    let value = String::from_utf8(out.stdout)?;
    let path = Path::new(value.trim());
    Ok(if path.is_absolute() {
        path.to_path_buf()
    } else {
        repo.join(path)
    })
}

fn excluded(repo: &Path, path: &str) -> Result<bool> {
    let out = command(repo, &["check-ignore", "-q", path])
        .with_context(|| format!("Could not check Git ignore in {}", repo.display()))?;
    match out.status.code() {
        Some(0 | 1) if !out.stderr.is_empty() => {
            bail!("Could not check Git ignore in {}", repo.display())
        }
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("Could not check Git ignore in {}", repo.display()),
    }
}

fn tracked(repo: &Path, path: &str) -> Result<bool> {
    let out = command(repo, &["ls-files", "--error-unmatch", "--", path])
        .with_context(|| format!("Could not check Git tracking in {}", repo.display()))?;
    match out.status.code() {
        Some(0) => Ok(true),
        Some(1) => Ok(false),
        _ => bail!("Could not check Git tracking in {}", repo.display()),
    }
}

fn safe_local_write(repo: &Path, path: &str, result: &mut RulesSyncReport) -> Result<bool> {
    let reason = if tracked(repo, path)? {
        Some("Git tracks that file in this repository; untrack it to get them")
    } else if !excluded(repo, path)? {
        Some("Git would not ignore that file; add it to .gitignore or the checkout’s Git exclude file to get them")
    } else {
        None
    };
    if let Some(reason) = reason {
        result.block(
            Code::CheckoutNeedsReview,
            format!("Wenlan didn't put rules in {path} because {reason}."),
        );
    }
    Ok(reason.is_none())
}

fn update_exclude(repo: &Path, claude: bool, codex: bool) -> Result<()> {
    let root = FileRoot::open(&git_common_dir(repo)?)?;
    let path = Path::new("info/exclude");
    let seen = root.read(path, false)?;
    let original = match &seen {
        Snapshot::File { .. } => text(&seen)?.to_owned(),
        Snapshot::Absent => String::new(),
        _ => bail!("Git exclude is not a regular file"),
    };
    let mut base = original.clone();
    let mut owned_before = String::new();
    if let Some(start) = base.find(EXCLUDE_START) {
        let end = base[start..]
            .find(EXCLUDE_END)
            .map(|n| start + n + EXCLUDE_END.len())
            .context("Git exclude Wenlan markers changed")?;
        owned_before = base[start..end].to_owned();
        base.replace_range(start..end, "");
    }
    let mut entries = Vec::new();
    for (enabled, name) in [(claude, "CLAUDE.local.md"), (codex, ".codex/config.toml")] {
        if owned_before.contains(&format!("\n{name}\n")) || (enabled && !excluded(repo, name)?) {
            entries.push(name);
        }
    }
    if !entries.is_empty() {
        if !base.is_empty() && !base.ends_with('\n') {
            base.push('\n');
        }
        base.push_str(EXCLUDE_START);
        for entry in entries {
            base.push_str(entry);
            base.push('\n');
        }
        base.push_str(EXCLUDE_END);
    }
    if base != original {
        ensure!(
            root.apply(path, &seen, &with_bytes(&seen, base.into_bytes()), false)?
                == ApplyOutcome::Applied,
            "Git exclude changed during sync"
        );
    }
    Ok(())
}

fn exclude_project_claude(repo: &Path) -> Result<Option<PathBuf>> {
    let out = command(repo, &["rev-parse", "--git-path", "info/exclude"])?;
    ensure!(
        out.status.success(),
        "Git couldn't locate info/exclude. Run `git status` and fix any errors"
    );
    let path = Path::new("info/exclude");
    let exclude = repo.join(String::from_utf8(out.stdout)?.trim_end_matches(['\r', '\n']));
    ensure!(exclude.ends_with(path), "unexpected Git exclude path");
    let git = exclude
        .parent()
        .and_then(Path::parent)
        .context("missing Git directory")?;
    let root = FileRoot::open(git)?;
    let seen = root
        .read(path, false)
        .context("Check read access to Git's info/exclude file")?;
    let mut bytes = match &seen {
        Snapshot::File { bytes, .. } => bytes.clone(),
        Snapshot::Absent => Vec::new(),
        _ => bail!("Git exclude is not a regular file"),
    };
    if bytes
        .split(|&b| b == b'\n')
        .any(|line| line.strip_suffix(b"\r").unwrap_or(line) == b"/CLAUDE.local.md")
    {
        return Ok(None);
    }
    if !bytes.is_empty() && !bytes.ends_with(b"\n") {
        bytes.push(b'\n');
    }
    bytes.extend_from_slice(b"/CLAUDE.local.md\n");
    ensure!(
        root.apply(path, &seen, &with_bytes(&seen, bytes), false)
            .context("Check write access to Git's info/exclude file")?
            == ApplyOutcome::Applied,
        "Git exclude changed during sync"
    );
    Ok(Some(exclude))
}

/// Write project rules in a block separate from the team checkout block.
pub(super) fn sync_project_claude(
    repo: &Path,
    rules: &str,
    prior: &mut Option<String>,
    result: &mut RulesSyncReport,
) -> Result<()> {
    let root_check = (|| -> Result<bool> {
        let output = command(repo, &["rev-parse", "--show-toplevel"])?;
        ensure!(output.status.success(), "not a Git checkout");
        let root = String::from_utf8(output.stdout)?;
        Ok(fs::canonicalize(repo)? == fs::canonicalize(root.trim())?)
    })();
    match root_check {
        Ok(true) => (),
        Ok(false) => {
            result.block(Code::CheckoutNeedsReview, format!("Wenlan couldn't put project rules in {} because it is not the Git checkout root; select the checkout root and sync again.", repo.display()));
            return Ok(());
        }
        Err(error) => {
            result.block(Code::CheckoutNeedsReview, format!("Wenlan couldn't put project rules in {} because the Git checkout could not be found; check the folder and sync again: {error}", repo.display()));
            return Ok(());
        }
    }
    let root = checkout_root(repo)?;
    let path = Path::new("CLAUDE.local.md");
    let current = root.read(path, false)?;
    let content = match &current {
        Snapshot::File { .. } => text(&current)?,
        Snapshot::Absent => "",
        _ => bail!("CLAUDE.local.md is not a regular file"),
    };
    let mut markers = Vec::new();
    let mut offset = 0;
    for line in content.split_inclusive('\n') {
        let text = line.trim_end_matches(['\r', '\n']);
        if text.starts_with("<!-- WENLAN PROJECT RULES")
            || text.starts_with("<!-- END WENLAN PROJECT RULES")
        {
            markers.push((offset, offset + line.len(), text));
        }
        offset += line.len();
    }
    let span = match markers.as_slice() {
        [] => None,
        [(start, _, first), (_, end, last)]
            if *first == PROJECT_START.trim_end() && *last == PROJECT_END.trim_end() =>
        {
            Some(*start..*end)
        }
        _ => {
            result.block(Code::CheckoutNeedsReview, format!("Wenlan couldn't update project rules in {}/CLAUDE.local.md because its project markers changed; repair the markers and sync again.", repo.display()));
            return Ok(());
        }
    };
    if let Some(range) = &span {
        let existing = content[range.clone()].replace("\r\n", "\n");
        if prior.as_deref().map(|text| text.replace("\r\n", "\n")) != Some(existing) {
            result.block(Code::CheckoutNeedsReview, format!("Your edits to the project rules in {}/CLAUDE.local.md were kept; check the block before syncing again.", repo.display()));
            return Ok(());
        }
    }
    if rules.is_empty() && span.is_none() {
        *prior = None;
        return Ok(());
    }
    let git_check =
        "Git couldn't check CLAUDE.local.md. Run `git status` in this checkout and fix any errors";
    let tracked_message = || {
        format!("Git tracks {}/CLAUDE.local.md, so Wenlan won't write project rules there. Untrack the file and sync again.", repo.display())
    };
    if tracked(repo, "CLAUDE.local.md").context(git_check)? {
        result.block(Code::CheckoutNeedsReview, tracked_message());
        return Ok(());
    }
    let mut note = String::new();
    if !rules.is_empty() && !excluded(repo, "CLAUDE.local.md").context(git_check)? {
        if let Some(exclude) = exclude_project_claude(repo)
            .context("Wenlan couldn't update Git's local exclude file")?
        {
            note = format!(
                " Wenlan added /CLAUDE.local.md to {}. You can remove that line.",
                exclude.display()
            );
        }
    }
    let newline = if content.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let block = if rules.is_empty() {
        String::new()
    } else {
        let body = rules.replace("\r\n", "\n");
        let body = if body.ends_with('\n') {
            body
        } else {
            format!("{body}\n")
        };
        format!("{PROJECT_START}{body}{PROJECT_END}").replace('\n', newline)
    };
    let mut next = content.to_owned();
    if let Some(span) = span {
        next.replace_range(span, &block);
    } else {
        if !next.is_empty() && !next.ends_with('\n') {
            next.push_str(newline);
        }
        if !next.is_empty() && !next.ends_with(&format!("{newline}{newline}")) {
            next.push_str(newline);
        }
        next.push_str(&block);
    }
    if !rules.is_empty() {
        let check = || format!("{git_check}.{note}");
        if tracked(repo, "CLAUDE.local.md").with_context(check)? {
            result.block(Code::CheckoutNeedsReview, tracked_message() + &note);
            return Ok(());
        }
        if !excluded(repo, "CLAUDE.local.md").with_context(check)? {
            result.block(
                Code::CheckoutNeedsReview,
                format!("A .gitignore rule un-ignores CLAUDE.local.md in {}. Remove the exception and sync again.{note}", repo.display()),
            );
            return Ok(());
        }
    }
    if write(
        &root,
        path,
        &current,
        (!next.is_empty()).then_some(next.as_str()),
    )
    .with_context(|| {
        format!("Couldn't write CLAUDE.local.md. Check the file and sync again.{note}")
    })? {
        result.written.push(repo.join(path).display().to_string());
    }
    *prior = (!block.is_empty()).then_some(block);
    Ok(())
}

/// Codex's folder under the tool home, the same place rule sync writes
/// `.codex/AGENTS.md`. Reading `CODEX_HOME` here would let a test or a
/// differently configured process read another Codex config.
pub(super) fn codex_home(home: &Path) -> PathBuf {
    home.join(".codex")
}

/// The person's Codex config, or `None` when they have none.
fn codex_config(codex_home: &Path) -> Result<Option<toml::Value>> {
    let source = match fs::read_to_string(codex_home.join("config.toml")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(
        toml::from_str(&source).context("invalid Codex config")?,
    ))
}

fn codex_trusted(codex_home: &Path, repo: &Path) -> Result<bool> {
    let Some(parsed) = codex_config(codex_home)? else {
        return Ok(false);
    };
    let canonical = repo.canonicalize()?;
    let common = command(repo, &["rev-parse", "--git-common-dir"])?;
    let common = String::from_utf8(common.stdout)?;
    let common = PathBuf::from(common.trim());
    let common = if common.is_absolute() {
        common
    } else {
        repo.join(common)
    };
    let main_checkout = common.parent().unwrap_or(&common).canonicalize().ok();
    Ok(config_trusts_path(
        &parsed,
        repo,
        &canonical,
        main_checkout.as_deref(),
    ))
}

fn config_trusts_path(
    parsed: &toml::Value,
    repo: &Path,
    canonical: &Path,
    main_checkout: Option<&Path>,
) -> bool {
    parsed
        .get("projects")
        .and_then(toml::Value::as_table)
        .is_some_and(|projects| {
            projects.iter().any(|(path, value)| {
                value.get("trust_level").and_then(toml::Value::as_str) == Some("trusted")
                    && (Path::new(path) == repo
                        || Path::new(path).canonicalize().ok().as_deref() == Some(canonical)
                        || main_checkout.is_some_and(|main| {
                            Path::new(path).canonicalize().ok().as_deref() == Some(main)
                        }))
            })
        })
}

fn codex_has_global_instructions(codex_home: &Path) -> Result<bool> {
    Ok(codex_config(codex_home)?
        .is_some_and(|parsed| parsed.get("developer_instructions").is_some()))
}

#[cfg(test)]
pub(crate) fn trust_config(path: &str) -> String {
    let mut project = toml::map::Map::new();
    project.insert("trust_level".into(), toml::Value::String("trusted".into()));
    let mut projects = toml::map::Map::new();
    projects.insert(path.into(), toml::Value::Table(project));
    let mut root = toml::map::Map::new();
    root.insert("projects".into(), toml::Value::Table(projects));
    toml::to_string(&toml::Value::Table(root)).unwrap()
}

#[allow(clippy::too_many_arguments)]
pub(super) fn sync(
    setup: &Setup,
    codex_home: &Path,
    settings: &Path,
    repo: &Path,
    project: &[TeamRuleLayer],
    authorized: &BTreeMap<String, &TeamRuleLayer>,
    claude_record: &mut Option<String>,
    codex_record: &mut Option<String>,
    codex_dir_created: &mut bool,
    receipts: &mut BTreeMap<PathBuf, ProposalReceipts>,
    result: &mut RulesSyncReport,
    person: bool,
    key: &str,
) -> Result<()> {
    let root = checkout_root(repo)?;
    let expected = local_text(project)?;
    let wanted = !project.is_empty();
    if !wanted {
        return revoke(
            setup,
            repo,
            key,
            claude_record,
            codex_record,
            codex_dir_created,
            receipts,
            result,
        );
    }
    // A broken personal Codex config must not keep the team rules out of
    // CLAUDE.local.md; this sync then leaves .codex/config.toml as it is.
    let codex_readable = codex_config(codex_home).is_ok();
    let trusted = codex_readable && codex_trusted(codex_home, repo)?;
    // Hide .codex/config.toml from Git only when Wenlan may write it: a
    // person's own untracked file must stay visible to `git status`.
    let codex_ours = match fs::read_to_string(repo.join(".codex/config.toml")) {
        Ok(existing) => existing.starts_with(CODEX_HEADER),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    };
    update_exclude(repo, true, trusted && codex_ours)?;
    let claude_safe = safe_local_write(repo, "CLAUDE.local.md", result)?;
    // A file that isn't Wenlan's is never written; the check below says so.
    let codex_safe = codex_readable
        && (!trusted || !codex_ours || safe_local_write(repo, ".codex/config.toml", result)?);
    if person && wanted {
        rebase_waiting_local(
            setup,
            &root,
            codex_home,
            repo,
            key,
            &expected,
            authorized,
            claude_record,
            codex_record,
            claude_safe,
            codex_safe,
        )?;
    }
    if claude_safe {
        let claude_path = Path::new("CLAUDE.local.md");
        let current = root.read(claude_path, false)?;
        let content = match &current {
            Snapshot::File { .. } => Some(text(&current)?),
            Snapshot::Absent => None,
            _ => bail!("CLAUDE.local.md is not a regular file"),
        };
        let prior = claude_record.as_deref();
        let span = content.map(managed_span).transpose().map(Option::flatten);
        match span {
        Err(_) => result.block(Code::CheckoutNeedsReview, format!("Your edits to the team rules in {}/CLAUDE.local.md were kept; run `wenlan rules shared-edits` to send or discard them.", repo.display())),
        Ok(span) => {
            let existing = content.and_then(|content| span.as_ref().map(|range| &content[range.clone()]));
            let missing_block = span.is_none() && prior.is_some();
            let changed = existing.map(|text| text.replace("\r\n", "\n"))
                != prior.map(|text| text.replace("\r\n", "\n"));
            let mut replace = !changed || missing_block;
            let mut rejected = false;
            // A CRLF file gets a CRLF block; review the LF text the rules were rendered from.
            let before = prior.unwrap_or_default().replace("\r\n", "\n");
            // A hand edit to the team's locked rules is put back, never
            // offered to the team (UX-RULE-SHARE-9).
            // Only against a block Wenlan has on record: a file it never
            // wrote is left for review as it is.
            let restored = (changed && !missing_block && prior.is_some())
                .then(|| put_back_locked(&before, &existing.unwrap_or_default().replace("\r\n", "\n"), project))
                .flatten();
            if restored.as_ref().is_some_and(|(fixed, _)| *fixed == before) {
                replace = true;
            }
            let mut refusal = None;
            if changed && !missing_block && !replace && person && wanted {
                let after = restored.as_ref().map_or_else(|| existing.unwrap_or_default().replace("\r\n", "\n"), |(fixed, _)| fixed.clone());
                match review(settings, setup, key, "CLAUDE.local.md", &before, &after, authorized, receipts) {
                    Ok(SharedReview::Decided { rejected: true }) => { replace = true; rejected = true; },
                    Ok(SharedReview::Decided { rejected: false }) => replace = true,
                    Ok(_) => (),
                    Err(error) => refusal = lock_refusal(&error),
                }
            }
            if !replace {
                if let (Some((fixed, space)), Some(range), Some(content)) = (&restored, span.clone(), content) {
                    // The person's other edits stay while they wait; the locked rules go back now.
                    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
                    let mut next = content.to_owned();
                    next.replace_range(range, &fixed.replace('\n', newline));
                    if write(&root, claude_path, &current, Some(&next))? { result.written.push(repo.join(claude_path).display().to_string()); }
                    put_back_note(result, &format!("{}/{}", repo.display(), "CLAUDE.local.md"), space);
                }
                match refusal {
                    Some(why) => result.block(Code::CheckoutNeedsReview, format!("{}/CLAUDE.local.md: {why}", repo.display())),
                    None => result.block(Code::SharedRuleNeedsConfirm, format!("Your edits to the team rules in {}/CLAUDE.local.md were kept; run `wenlan rules shared-edits` to send or discard them.", repo.display())),
                }
            } else {
                if let Some((_, space)) = &restored {
                    put_back_note(result, &format!("{}/{}", repo.display(), "CLAUDE.local.md"), space);
                }
                let mut next = content.unwrap_or_default().to_owned();
                let newline = if next.contains("\r\n") { "\r\n" } else { "\n" };
                let block = wanted.then(|| format!("{START}{expected}{END}").replace('\n', newline));
                if let Some(range) = span {
                    next.replace_range(range, block.as_deref().unwrap_or(""));
                } else if let Some(block) = &block {
                    if !next.is_empty() && !next.ends_with('\n') { next.push_str(newline); }
                    if !next.is_empty() && !next.ends_with(&format!("{newline}{newline}")) { next.push_str(newline); }
                    next.push_str(block);
                }
                let desired = if next.is_empty() { None } else { Some(next.as_str()) };
                if write(&root, claude_path, &current, desired)? { result.written.push(repo.join(claude_path).display().to_string()); }
                *claude_record = block;
                receipts.remove(&alias(key, "CLAUDE.local.md"));
                if missing_block { result.block(Code::CheckoutNeedsReview, format!("Wenlan put the team rules back in {}/CLAUDE.local.md.", repo.display())); }
                if rejected { rulesync_layers::report_rejection(result); }
            }
        }
    }
    }
    let codex_path = Path::new(".codex/config.toml");
    if !codex_readable {
        result.block(
            Code::CheckoutNeedsReview,
            format!(
                "Wenlan couldn't read your Codex settings in ~/.codex/config.toml, so Codex won't get team rules in {} until that file is fixed.",
                repo.file_name().unwrap_or_default().to_string_lossy()
            ),
        );
    }
    if !codex_safe {
        return Ok(());
    }
    if codex_has_global_instructions(codex_home)? {
        result.block(
            Code::CheckoutNeedsReview,
            "Wenlan didn't put team rules in .codex/config.toml because your personal Codex config already sets developer_instructions; remove that setting before syncing repository rules.",
        );
        return Ok(());
    }
    let current = root.read(codex_path, false)?;
    let current_text = match &current {
        Snapshot::File { .. } => Some(text(&current)?),
        Snapshot::Absent => None,
        _ => bail!("Codex checkout config is not a regular file"),
    };
    if wanted && !trusted {
        result.block(
            Code::CheckoutNeedsReview,
            format!(
                "Codex won't get the team rules in {} until you trust this repository in Codex: set [projects.{}] trust_level = \"trusted\" in ~/.codex/config.toml.",
                repo.file_name().unwrap_or_default().to_string_lossy(),
                codex_string(&repo.display().to_string())
            ),
        );
    }
    if current_text.is_some_and(|value| !value.starts_with(CODEX_HEADER))
        || (current_text.is_some() && tracked(repo, ".codex/config.toml")?)
    {
        result.block(
            Code::CheckoutNeedsReview,
            format!(
                "Wenlan didn't change {}/.codex/config.toml because it isn't Wenlan's file.",
                repo.display()
            ),
        );
    } else if current_text
        .zip(codex_record.as_deref())
        .is_some_and(|(current, prior)| codex_unmanaged_changed(current, prior))
    {
        result.block(Code::CheckoutNeedsReview, format!("Wenlan didn't change {}/.codex/config.toml because it has your own settings. Move those settings to your personal Codex config, then sync again.", repo.display()));
    } else {
        let missing_codex = codex_record.is_some() && current_text.is_none() && wanted && trusted;
        let mut held = missing_codex && !person;
        // A hand edit to the team's locked rules: the instructions with them
        // put back, and the project to name (UX-RULE-SHARE-9).
        let mut restored = None;
        let mut codex_refusal = None;
        if let Some(after) = current_text {
            if codex_record.as_deref() != Some(after) {
                if let Some(before) = codex_record.as_deref() {
                    let instructions = codex_instructions(before)
                        .and_then(|before| Ok((before, codex_instructions(after)?)));
                    restored = instructions
                        .as_ref()
                        .ok()
                        .and_then(|(before, after)| put_back_locked(before, after, project));
                    let only_locked = restored.as_ref().is_some_and(|(fixed, _)| {
                        instructions
                            .as_ref()
                            .is_ok_and(|(before, _)| fixed == before)
                    });
                    if only_locked {
                        held = false;
                    } else {
                        let decision = instructions.and_then(|(before, after)| {
                            let after = restored.as_ref().map_or(after, |(fixed, _)| fixed.clone());
                            review(
                                settings,
                                setup,
                                key,
                                ".codex/config.toml",
                                &before,
                                &after,
                                authorized,
                                receipts,
                            )
                        });
                        codex_refusal = decision.as_ref().err().and_then(lock_refusal);
                        let decided = matches!(&decision, Ok(SharedReview::Decided { .. }));
                        if person
                            && matches!(&decision, Ok(SharedReview::Decided { rejected: true }))
                        {
                            rulesync_layers::report_rejection(result);
                        }
                        held = !person || !decided;
                    }
                } else {
                    held = true;
                }
            }
        }
        if let Some((_, space)) = &restored {
            put_back_note(
                result,
                &format!("{}/{}", repo.display(), ".codex/config.toml"),
                space,
            );
        }
        if held {
            if let (Some((fixed, _)), Some(after)) = (&restored, current_text) {
                // The person's other edits stay while they wait; the locked
                // rules go back now.
                let next = replace_codex_instructions(after, fixed)?;
                if write(&root, codex_path, &current, Some(&next))? {
                    result
                        .written
                        .push(repo.join(codex_path).display().to_string());
                }
            }
            if codex_record.is_some() && current_text.is_none() {
                result.block(Code::CheckoutNeedsReview, format!("Wenlan will put the team rules back in {}/.codex/config.toml on the next sync.", repo.display()));
            } else if let Some(why) = &codex_refusal {
                result.block(
                    Code::CheckoutNeedsReview,
                    format!("{}/.codex/config.toml: {why}", repo.display()),
                );
            } else {
                result.block(Code::SharedRuleNeedsConfirm, format!("Your edits to the team rules in {}/.codex/config.toml were kept; run `wenlan rules shared-edits` to send or discard them.", repo.display()));
            }
        } else {
            let next = if wanted && trusted {
                Some(format!(
                    "{CODEX_HEADER}developer_instructions = {}\n",
                    codex_string(&expected)
                ))
            } else {
                None
            };
            if next.is_some() && current_text.is_none() && !repo.join(".codex").exists() {
                fs::create_dir_all(repo.join(".codex"))?;
                *codex_dir_created = true;
            }
            if write(&root, codex_path, &current, next.as_deref())? {
                result
                    .written
                    .push(repo.join(codex_path).display().to_string());
                if missing_codex {
                    result.block(
                        Code::CheckoutNeedsReview,
                        format!(
                            "Wenlan put the team rules back in {}/.codex/config.toml.",
                            repo.display()
                        ),
                    );
                }
            }
            *codex_record = next;
            if !wanted || !trusted {
                let directory = repo.join(".codex");
                if *codex_dir_created
                    && directory.is_dir()
                    && fs::read_dir(&directory)?.next().is_none()
                {
                    fs::remove_dir(directory)?;
                    *codex_dir_created = false;
                }
            }
        }
    }
    update_exclude(repo, claude_record.is_some(), codex_record.is_some())?;
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::rulesync_routes::report;
    use wenlan_core::rulesync_team;

    #[test]
    fn project_rules_exclude_claude_local_once_on_first_sync() {
        let home = tempfile::tempdir().unwrap();
        temp_env::with_vars(
            [
                ("HOME", Some(home.path().to_str().unwrap())),
                ("XDG_CONFIG_HOME", None),
                ("GIT_CONFIG_GLOBAL", None),
                ("GIT_CONFIG_NOSYSTEM", Some("1")),
            ],
            || {
                let repo = home.path().join("repo");
                fs::create_dir(&repo).unwrap();
                assert!(command(&repo, &["init", "--quiet"])
                    .unwrap()
                    .status
                    .success());
                let exclude = repo.join(".git/info/exclude");
                fs::create_dir_all(exclude.parent().unwrap()).unwrap();
                fs::write(&exclude, "/keep").unwrap();
                assert!(!excluded(&repo, "CLAUDE.local.md").unwrap());
                let mut prior = None;
                let ignore = repo.join(".gitignore");
                fs::write(&ignore, "!CLAUDE.local.md\n").unwrap();
                for added in [true, false] {
                    let mut blocked = report("Project rules");
                    sync_project_claude(&repo, "Private.", &mut prior, &mut blocked).unwrap();
                    assert!(
                        blocked.blocked[0].contains(".gitignore rule un-ignores CLAUDE.local.md")
                    );
                    assert_eq!(
                        blocked.blocked[0].contains(&exclude.display().to_string()),
                        added
                    );
                    assert!(!repo.join("CLAUDE.local.md").exists());
                    assert!(prior.is_none());
                }
                fs::remove_file(ignore).unwrap();
                fs::write(&exclude, "/keep").unwrap();
                let mut result = report("Project rules");
                for _ in 0..2 {
                    sync_project_claude(&repo, "Keep releases small.", &mut prior, &mut result)
                        .unwrap();
                    assert!(result.blocked.is_empty(), "{result:?}");
                    assert!(fs::read_to_string(repo.join("CLAUDE.local.md"))
                        .unwrap()
                        .contains("Keep releases small."));
                    assert_eq!(
                        fs::read_to_string(&exclude).unwrap(),
                        "/keep\n/CLAUDE.local.md\n"
                    );
                }
                let status = command(&repo, &["status", "--porcelain"]).unwrap();
                assert!(
                    status.status.success() && status.stdout.is_empty(),
                    "{status:?}"
                );
            },
        );
    }

    #[test]
    #[ignore = "creates persistent scratch repositories for a manual Codex run"]
    fn checkout_codex_files_for_a_real_codex_run() {
        let Some(root) = std::env::var_os("WENLAN_TEST_CODEX_CHECK_DIR").map(PathBuf::from) else {
            return;
        };
        assert!(root.is_absolute());
        fs::create_dir_all(&root).unwrap();
        assert!(
            fs::read_dir(&root).unwrap().next().is_none(),
            "use an empty check directory"
        );
        let codex_home = root.join("codex-home");
        let data = root.join("data");
        fs::create_dir(&codex_home).unwrap();
        fs::create_dir(&data).unwrap();
        let setup = Setup {
            home: codex_home.clone(),
            data: data.clone(),
            binary: PathBuf::from("unused"),
        };
        let remote = "https://github.com/fixture/codex-check.git";
        let repo_id = rulesync_team::repo_identity(remote).unwrap();
        let trusted = root.join("trusted-repo");
        let untrusted = root.join("untrusted-repo");
        for repo in [&trusted, &untrusted] {
            fs::create_dir(repo).unwrap();
            assert!(command(repo, &["init", "--quiet"])
                .unwrap()
                .status
                .success());
            assert!(command(repo, &["remote", "add", "origin", remote])
                .unwrap()
                .status
                .success());
        }
        fs::write(
            codex_home.join("config.toml"),
            trust_config(&trusted.display().to_string()),
        )
        .unwrap();
        let project = TeamRuleLayer {
            id: "project-codex-check".into(),
            name: "Codex check project".into(),
            markdown: "- WENLAN_PROJECT_CHECK_TOKEN".into(),
            revision: "b".repeat(64),
            synced_at: "2026-11-26".into(),
            approved_at: None,
            locked: Vec::new(),
            project: Some(wenlan_types::team::TeamRulesProject {
                space: "Codex check".into(),
                space_id: "codex-check".into(),
                repo_id: Some(repo_id),
            }),
            skills: Vec::new(),
            proposal_decisions: BTreeMap::new(),
        };
        let authorized = [&project]
            .into_iter()
            .map(|layer| (rulesync_layers::key(layer).unwrap(), layer))
            .collect();
        for repo in [&trusted, &untrusted] {
            let mut claude = None;
            let mut codex = None;
            let mut codex_dir_created = false;
            let mut receipts = BTreeMap::new();
            let mut result = report("checkout");
            sync(
                &setup,
                &codex_home,
                &data.join("shared-spaces.json"),
                repo,
                std::slice::from_ref(&project),
                &authorized,
                &mut claude,
                &mut codex,
                &mut codex_dir_created,
                &mut receipts,
                &mut result,
                true,
                &wenlan_core::rulesync_personal::fingerprint(repo).unwrap(),
            )
            .unwrap();
            assert!(repo.join("CLAUDE.local.md").exists());
        }
        let content = fs::read_to_string(trusted.join(".codex/config.toml")).unwrap();
        assert!(content.contains("WENLAN_PROJECT_CHECK_TOKEN"));
        assert!(!untrusted.join(".codex/config.toml").exists());
    }

    /// A person's home, data root and one checkout whose origin is
    /// `rulesync_layers::tests::REMOTE`, synced with the layers of `settings`.
    pub(crate) struct Fixture {
        _temp: tempfile::TempDir,
        pub(crate) setup: Setup,
        pub(crate) repo: PathBuf,
        key: String,
        pub(crate) settings: PathBuf,
        writer: wenlan_core::team::Member,
        pub(crate) project: Vec<TeamRuleLayer>,
        claude: Option<String>,
        codex: Option<String>,
        codex_dir_created: bool,
        receipts: BTreeMap<PathBuf, ProposalReceipts>,
    }

    impl Fixture {
        fn new() -> Self {
            let mut fixture = Self::build(|data| {
                let (settings, _, writer) = crate::rulesync_layers::tests::hosted_fixture(data);
                (settings, writer)
            });
            fixture.project = rulesync_team::load_project_layers(&fixture.settings).unwrap();
            assert!(!fixture.project.is_empty());
            fixture
        }

        /// A checkout of a team kept elsewhere (`settings`), with the
        /// layers the checkout sync itself selects for this repository.
        pub(crate) fn for_settings(settings: &Path, writer: wenlan_core::team::Member) -> Self {
            let mut fixture = Self::build(|_| (settings.to_path_buf(), writer));
            fixture.reload();
            fixture
        }

        /// Selects the layers again, as the checkout sync does.
        pub(crate) fn reload(&mut self) {
            let repo_id = rulesync_team::repo_identity(crate::rulesync_layers::tests::REMOTE);
            self.project =
                crate::rulesync_checkout::layers_for_repo(&self.settings, repo_id.as_deref())
                    .unwrap();
        }

        fn build(team: impl FnOnce(&Path) -> (PathBuf, wenlan_core::team::Member)) -> Self {
            let temp = tempfile::tempdir().unwrap();
            let setup = Setup {
                home: temp.path().join("home"),
                data: temp.path().join("data"),
                binary: PathBuf::from("unused"),
            };
            fs::create_dir_all(setup.home.join(".codex")).unwrap();
            fs::create_dir(&setup.data).unwrap();
            let repo = temp.path().join("repo");
            fs::create_dir(&repo).unwrap();
            assert!(command(&repo, &["init", "--quiet"])
                .unwrap()
                .status
                .success());
            assert!(command(
                &repo,
                &[
                    "remote",
                    "add",
                    "origin",
                    crate::rulesync_layers::tests::REMOTE
                ]
            )
            .unwrap()
            .status
            .success());
            let (settings, writer) = team(&setup.data);
            fs::create_dir(setup.data.join("checkouts")).unwrap();
            let key = wenlan_core::rulesync_personal::fingerprint(&repo).unwrap();
            fs::write(
                setup.data.join(format!("checkouts/{key}.json")),
                serde_json::to_vec(&serde_json::json!({"format": 1, "checkout": {
                    "repo": repo, "files": {}, "skills": {}, "pending": null, "unresolved": []
                }}))
                .unwrap(),
            )
            .unwrap();
            Self {
                _temp: temp,
                setup,
                repo,
                key,
                settings,
                writer,
                project: Vec::new(),
                claude: None,
                codex: None,
                codex_dir_created: false,
                receipts: BTreeMap::new(),
            }
        }

        pub(crate) fn trust(&self) {
            fs::write(
                self.setup.home.join(".codex/config.toml"),
                trust_config(&self.repo.display().to_string()),
            )
            .unwrap();
        }

        pub(crate) fn run(&mut self) -> RulesSyncReport {
            self.run_as(true)
        }

        fn run_as(&mut self, person: bool) -> RulesSyncReport {
            let mut result = report("checkout");
            let (authorized, _) = rulesync_layers::checkout_keys(&self.project).unwrap();
            sync(
                &self.setup,
                &self.setup.home.join(".codex"),
                &self.settings,
                &self.repo,
                &self.project,
                &authorized,
                &mut self.claude,
                &mut self.codex,
                &mut self.codex_dir_created,
                &mut self.receipts,
                &mut result,
                person,
                &self.key,
            )
            .unwrap();
            result
        }

        fn approve_rules(&mut self, space: &str, markdown: &str) {
            let proposal =
                rulesync_team::update_hosted_rules(&self.settings, space, markdown).unwrap();
            if space == rulesync_team::SPACE {
                rulesync_team::decide_local_proposal(&self.settings, &proposal, true).unwrap();
            } else {
                rulesync_team::decide_local_space_proposal(&self.settings, space, &proposal, true)
                    .unwrap();
                self.project = rulesync_team::load_project_layers(&self.settings).unwrap();
            }
        }

        fn decide_edit(&self, id: String) {
            crate::rulesync_routes::decide_shared_edit_at(
                &self.setup,
                &self.settings,
                wenlan_types::rulesync::SharedEditDecisionRequest { id, send: true },
            )
            .unwrap();
        }

        fn pending_team_count(&self) -> usize {
            use wenlan_core::team::{self, CredentialKind};
            rulesync_team::pending_proposals(
                &self.settings.with_file_name(team::TEAM_FILE),
                &self.settings,
                crate::rulesync_layers::tests::PROJECT,
                &self.writer.id,
                CredentialKind::BrowserSession,
            )
            .unwrap()
            .len()
        }
    }

    #[test]
    fn checkout_local_files_get_project_rules_in_a_matching_repo() {
        let mut f = Fixture::new();
        f.trust();
        let before = fs::read(f.repo.join(".gitignore")).ok();
        f.run();
        let content = fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap();
        // UX-RULE-SHARE-3: the team-wide rules are in the person's own tool
        // files, not in a checkout.
        assert!(!content.contains("## Team rules"), "{content}");
        assert!(content.contains("## Project rules"), "{content}");
        assert!(content.contains(OWN_RULES_WIN), "{content}");
        assert!(!content.contains(OLDER_PRECEDENCE), "{content}");
        assert_eq!(fs::read(f.repo.join(".gitignore")).ok(), before);
        let exclude =
            fs::read_to_string(git_common_dir(&f.repo).unwrap().join("info/exclude")).unwrap();
        assert!(exclude.contains("CLAUDE.local.md"));
        assert!(exclude.contains(".codex/config.toml"));
        f.run();
        let repeated =
            fs::read_to_string(git_common_dir(&f.repo).unwrap().join("info/exclude")).unwrap();
        assert_eq!(repeated.matches("CLAUDE.local.md").count(), 1);
        assert_eq!(repeated.matches(".codex/config.toml").count(), 1);
        assert!(command(&f.repo, &["status", "--porcelain"])
            .unwrap()
            .stdout
            .is_empty());

        // Files an older release wrote, where the team's project rules won,
        // are rewritten quietly as Wenlan's own: no review, no proposal.
        f.as_an_older_release_wrote_them();
        let report = f.run();
        assert!(report.blocked.is_empty(), "{report:?}");
        assert_eq!(report.written.len(), 2, "{report:?}");
        f.assert_own_rules_win(None);
        assert_eq!(f.pending_team_count(), 0);
        assert!(f.receipts.is_empty());
    }

    /// The sentence an older release wrote in each project section, where
    /// the team's project rules won.
    const OLDER_PRECEDENCE: &str =
        "Rules are listed from broadest to most specific. When two disagree, follow the later one.";
    const OWN_RULES_WIN: &str = "My own rules win when they disagree with these. When two of my \
         team's rules disagree, follow the later one.";

    impl Fixture {
        /// Both checkout files and their records as an older release left them.
        fn as_an_older_release_wrote_them(&mut self) {
            for name in ["CLAUDE.local.md", ".codex/config.toml"] {
                let path = self.repo.join(name);
                let older = fs::read_to_string(&path)
                    .unwrap()
                    .replace(OWN_RULES_WIN, OLDER_PRECEDENCE);
                fs::write(path, older).unwrap();
            }
            for record in [&mut self.claude, &mut self.codex] {
                *record = record
                    .as_deref()
                    .map(|text| text.replace(OWN_RULES_WIN, OLDER_PRECEDENCE));
            }
        }

        /// Both checkout files say the person's own rules win, and hold `line`.
        fn assert_own_rules_win(&self, line: Option<&str>) {
            for name in ["CLAUDE.local.md", ".codex/config.toml"] {
                let now = file_rules(&self.repo, name);
                assert!(
                    now.contains(OWN_RULES_WIN) && !now.contains(OLDER_PRECEDENCE),
                    "{name}: {now}"
                );
                assert!(line.is_none_or(|line| now.contains(line)), "{name}: {now}");
            }
        }
    }

    const LOCKED_RULE: &str = "- Open a pull request; never push to main.";

    impl Fixture {
        /// The project's page with a second rule group, locked for safety,
        /// as a member receives it (UX-RULE-SHARE-9). Both files were
        /// delivered before the lock came.
        fn with_a_locked_rule(&mut self) {
            self.trust();
            self.approve_rules(
                crate::rulesync_layers::tests::PROJECT,
                &format!(
                    "{}\n## Never push to main\n{LOCKED_RULE}\n",
                    crate::rulesync_layers::tests::APPROVED
                ),
            );
            assert!(self.run().blocked.is_empty());
            self.project[0].locked = vec![wenlan_types::team::TeamRuleLock {
                heading: "Never push to main".into(),
                reason: wenlan_types::team::TeamLockReason::Safety,
                by: Some("Amy".into()),
                at: "2026-12-11T09:00:00Z".into(),
            }];
        }
    }

    /// UX-RULE-SHARE-9, UX-SKILL-9: the rules a team locked are taken out of
    /// the project's block and written in a block of their own, last, in
    /// CLAUDE.local.md and Codex's instructions, saying they win. Files
    /// delivered before the lock are rewritten quietly as Wenlan's own.
    #[test]
    fn checkout_local_locked_rules_come_last_and_arrive_quietly() {
        let mut f = Fixture::new();
        f.with_a_locked_rule();
        let report = f.run();
        assert!(report.blocked.is_empty(), "{report:?}");
        assert_eq!(report.written.len(), 2, "{report:?}");
        assert_eq!(f.pending_team_count(), 0);
        assert!(f.receipts.is_empty());
        for name in ["CLAUDE.local.md", ".codex/config.toml"] {
            let rules = file_rules(&f.repo, name);
            assert_eq!(rules.matches(LOCKED_RULE).count(), 1, "{name}: {rules}");
            let open = rules.find("## Project rules for").unwrap();
            let locked = rules.find(" (locked)\n").expect("the locked block");
            assert!(
                open < rules.find("Use the approved checklist.").unwrap()
                    && rules.find("Use the approved checklist.").unwrap() < locked
                    && locked < rules.find(LOCKED_RULE).unwrap(),
                "{name}: {rules}"
            );
            assert!(
                rules.contains(wenlan_core::rulesync_team_part::TEAM_RULES_LOCKED_WIN_HERE),
                "{name}: {rules}"
            );
            assert!(
                rules.contains("locked these for safety or permissions."),
                "{rules}"
            );
            let blocks = rulesync_layers::blocks(&rules).unwrap();
            assert_eq!(blocks.len(), 2, "{name}: {rules}");
        }
        f.assert_own_rules_win(None);
        // Unlocked again: back in the project's block, quietly.
        f.project[0].locked.clear();
        let report = f.run();
        assert!(report.blocked.is_empty(), "{report:?}");
        for name in ["CLAUDE.local.md", ".codex/config.toml"] {
            let rules = file_rules(&f.repo, name);
            assert!(!rules.contains("(locked)"), "{name}: {rules}");
            assert_eq!(rules.matches(LOCKED_RULE).count(), 1, "{name}: {rules}");
        }
    }

    /// UX-RULE-SHARE-9: a hand edit to the locked block is put back at the
    /// next sync and never offered to the team; the sync says how to change
    /// it. An edit to the project's own rules beside it still waits as an
    /// offer, with the locked rule left where it is on the team's page.
    #[test]
    fn checkout_local_locked_block_hand_edit_is_put_back() {
        let mut f = Fixture::new();
        f.with_a_locked_rule();
        f.project[0].name = "Fixture team".into();
        assert!(f.run().blocked.is_empty());
        let delivered: Vec<String> = ["CLAUDE.local.md", ".codex/config.toml"]
            .iter()
            .map(|name| fs::read_to_string(f.repo.join(name)).unwrap())
            .collect();
        for (name, text) in ["CLAUDE.local.md", ".codex/config.toml"]
            .iter()
            .zip(&delivered)
        {
            fs::write(
                f.repo.join(name),
                text.replace("never push to main", "push when sure"),
            )
            .unwrap();
        }
        let report = f.run();
        for (name, text) in ["CLAUDE.local.md", ".codex/config.toml"]
            .iter()
            .zip(&delivered)
        {
            assert_eq!(
                &fs::read_to_string(f.repo.join(name)).unwrap(),
                text,
                "{name}"
            );
            // A note, not a blocked item: nothing is left to do.
            assert!(
                report.message.contains(&format!(
                    "Wenlan put the team's locked rules in {}/{name} back. To change one, offer a change: wenlan team rules offer --space \"B1 test project\" --team \"Fixture team\" FILE",
                    f.repo.display(),
                )),
                "{report:?}"
            );
        }
        assert!(report.blocked.is_empty(), "{report:?}");
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .is_empty());
        assert_eq!(f.pending_team_count(), 0);

        // Both at once: the locked rule goes back now, the other edit waits.
        let claude = f.repo.join("CLAUDE.local.md");
        let both = delivered[0]
            .replace("never push to main", "push when sure")
            .replace("Use the approved checklist.", "Use my checklist.");
        fs::write(&claude, &both).unwrap();
        let report = f.run();
        let now = fs::read_to_string(&claude).unwrap();
        assert!(
            now.contains("Use my checklist.") && now.contains(LOCKED_RULE),
            "{now}"
        );
        assert!(!now.contains("push when sure"), "{now}");
        assert!(report.message.contains("put the team's locked rules"));
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("shared-edits")));
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        let waiting = answers.waiting.values().next().expect("the waiting edit");
        assert_eq!(
            waiting.markdown,
            format!("Use my checklist.\n\n## Never push to main\n{LOCKED_RULE}\n")
        );
        // The waiting edit is found in the file, which shows only the open
        // rules, so it can be sent.
        assert!(waiting
            .files
            .iter()
            .all(|file| rulesync_layers::waiting_in_file(
                waiting,
                file,
                Path::new(""),
                &f.setup.data,
                &f.setup.home,
            )));
    }

    /// UX-RULE-SHARE-9: a lock or an unlock is not a revocation: the file
    /// is laid out again quietly. A hand edit made on the file as written
    /// before the lock is not offered, and says why.
    #[test]
    fn checkout_local_lock_changes_relayout_and_refuse_older_edits() {
        let mut f = Fixture::new();
        f.with_a_locked_rule();
        assert!(f.run().blocked.is_empty());
        let claude = f.repo.join("CLAUDE.local.md");
        let locked = f.project[0].locked.clone();
        f.project[0].locked.clear();
        // The locked block's key is no longer written, but its layer is
        // still received: nothing is pruned as revoked.
        let delivered = fs::read_to_string(&claude).unwrap();
        let (authorized, _) = rulesync_layers::checkout_keys(&f.project).unwrap();
        let mut result = report("checkout");
        prune_inaccessible(
            &f.setup,
            &f.repo,
            &f.key,
            &authorized,
            &mut f.claude,
            &mut f.codex,
            &mut f.receipts,
            &mut result,
        )
        .unwrap();
        assert!(result.blocked.is_empty(), "{result:?}");
        assert_eq!(fs::read_to_string(&claude).unwrap(), delivered);
        let report = f.run();
        assert!(report.blocked.is_empty(), "{report:?}");
        let text = fs::read_to_string(&claude).unwrap();
        assert!(!text.contains("(locked)"), "{text}");
        assert!(text.contains(LOCKED_RULE), "{text}");
        assert!(fs::read_dir(&f.repo).unwrap().all(|entry| !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .contains("revoked")));

        // Edited while unlocked, then the team locks the rule.
        fs::write(
            &claude,
            text.replace("Use the approved checklist.", "Use my checklist."),
        )
        .unwrap();
        f.project[0].locked = locked;
        let report = f.run();
        assert!(
            report
                .blocked
                .iter()
                .any(|line| line.contains(rulesync_layers::LOCKS_CHANGED_SINCE_WRITTEN)),
            "{report:?}"
        );
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .is_empty());
        assert_eq!(f.pending_team_count(), 0);
        assert!(fs::read_to_string(&claude)
            .unwrap()
            .contains("Use my checklist."));
    }

    #[test]
    fn checkout_local_files_skip_a_repo_of_no_team_project() {
        let mut f = Fixture::new();
        f.project.clear();
        f.run();
        assert!(!f.repo.join("CLAUDE.local.md").exists());
    }

    #[test]
    fn checkout_codex_config_written_only_when_trusted() {
        let mut f = Fixture::new();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("until you trust")
                && line.contains(&format!(
                    "[projects.{}]",
                    codex_string(&f.repo.display().to_string())
                ))
                && line.contains("~/.codex/config.toml")));
        assert!(!f.repo.join(".codex/config.toml").exists());
        f.trust();
        f.run();
        let content = fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap();
        assert!(content.starts_with(CODEX_HEADER));
        let value: toml::Value = toml::from_str(&content).unwrap();
        assert!(value
            .get("developer_instructions")
            .unwrap()
            .as_str()
            .unwrap()
            .contains("## Project rules"));
        fs::remove_file(f.setup.home.join(".codex/config.toml")).unwrap();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("until you trust")));
        assert!(!f.repo.join(".codex/config.toml").exists());
    }

    #[test]
    fn codex_trust_reader_round_trips_windows_style_project_paths() {
        let path = r"C:\Users\me\repo";
        let encoded = trust_config(path);
        let parsed: toml::Value = toml::from_str(&encoded).unwrap();
        assert_eq!(
            parsed["projects"][path]["trust_level"].as_str(),
            Some("trusted")
        );
        assert!(config_trusts_path(
            &parsed,
            Path::new(path),
            Path::new(path),
            None
        ));
    }

    #[test]
    fn checkout_codex_trust_on_main_checkout_applies_to_linked_worktree() {
        let f = Fixture::new();
        let main = f._temp.path().join("main");
        fs::create_dir(&main).unwrap();
        assert!(command(&main, &["init", "--quiet"])
            .unwrap()
            .status
            .success());
        assert!(command(
            &main,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-m",
                "init"
            ]
        )
        .unwrap()
        .status
        .success());
        let linked = f._temp.path().join("linked");
        assert!(command(
            &main,
            &["worktree", "add", "--detach", linked.to_str().unwrap()]
        )
        .unwrap()
        .status
        .success());
        fs::write(
            f.setup.home.join(".codex/config.toml"),
            trust_config(&main.display().to_string()),
        )
        .unwrap();
        assert!(codex_trusted(&f.setup.home.join(".codex"), &linked).unwrap());
    }

    #[test]
    fn checkout_codex_global_instructions_prevent_project_instructions() {
        let mut f = Fixture::new();
        fs::write(
            f.setup.home.join(".codex/config.toml"),
            format!(
                "developer_instructions = 'personal instructions'\n{}",
                trust_config(&f.repo.display().to_string())
            ),
        )
        .unwrap();
        assert!(codex_trusted(&f.setup.home.join(".codex"), &f.repo).unwrap());
        let report = f.run();
        assert!(!f.repo.join(".codex/config.toml").exists());
        assert!(report.blocked.iter().any(|line| {
            line.contains("personal Codex config") && line.contains("developer_instructions")
        }));
    }

    #[test]
    fn rulesync_checkout_codex_quoted_edit_stays_waiting_for_confirmation() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join(".codex/config.toml");
        let value = codex_instructions(&fs::read_to_string(&path).unwrap())
            .unwrap()
            .replacen(
                "Use the approved checklist.",
                "Use the \"quoted\" checklist.",
                1,
            );
        let edited = format!(
            "{CODEX_HEADER}developer_instructions = {}\n",
            serde_json::to_string(&value).unwrap()
        );
        assert!(edited.contains("\\\"quoted\\\""));
        fs::write(&path, &edited).unwrap();
        f.run();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(answers.waiting.len(), 1);
        let edit = answers.waiting.values().next().unwrap();
        assert_eq!(edit.files.len(), 1);
        assert!(rulesync_layers::waiting_in_file(
            edit,
            &edit.files[0],
            &f.settings,
            &f.setup.data,
            &f.setup.home
        ));
        assert_eq!(fs::read_to_string(path).unwrap(), edited);
    }

    #[test]
    fn checkout_codex_config_refuses_a_file_that_is_not_wenlans() {
        let mut f = Fixture::new();
        f.trust();
        fs::create_dir(f.repo.join(".codex")).unwrap();
        fs::write(
            f.repo.join(".codex/config.toml"),
            "developer_instructions = 'mine'\n",
        )
        .unwrap();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("isn't Wenlan's file")));
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            "developer_instructions = 'mine'\n"
        );
        // The person's own untracked file stays visible to Git.
        assert!(!excluded(&f.repo, ".codex/config.toml").unwrap());
        assert!(excluded(&f.repo, "CLAUDE.local.md").unwrap());
    }

    #[test]
    fn checkout_codex_config_refuses_a_tracked_wenlan_header() {
        let mut f = Fixture::new();
        f.trust();
        fs::create_dir(f.repo.join(".codex")).unwrap();
        let existing = format!("{CODEX_HEADER}developer_instructions = 'keep'\n");
        fs::write(f.repo.join(".codex/config.toml"), &existing).unwrap();
        assert!(command(&f.repo, &["add", ".codex/config.toml"])
            .unwrap()
            .status
            .success());
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("Git tracks that file")));
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            existing
        );
    }

    #[test]
    fn checkout_local_tracked_files_are_refused_without_changes() {
        let mut f = Fixture::new();
        f.trust();
        fs::write(f.repo.join("CLAUDE.local.md"), "My tracked Claude text.\n").unwrap();
        fs::create_dir(f.repo.join(".codex")).unwrap();
        fs::write(f.repo.join(".codex/config.toml"), "model = 'mine'\n").unwrap();
        assert!(command(
            &f.repo,
            &["add", "-f", "CLAUDE.local.md", ".codex/config.toml"]
        )
        .unwrap()
        .status
        .success());
        let report = f.run();
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            "My tracked Claude text.\n"
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            "model = 'mine'\n"
        );
        assert_eq!(
            report
                .blocked
                .iter()
                .filter(|line| line.contains("Git tracks"))
                .count(),
            1
        );
        // The tracked Codex file isn't Wenlan's, so it is refused as such.
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("isn't Wenlan's file")));
    }

    #[test]
    fn checkout_local_negated_ignore_refuses_both_files() {
        let mut f = Fixture::new();
        f.trust();
        fs::write(
            f.repo.join(".gitignore"),
            "!CLAUDE.local.md\n!.codex/config.toml\n",
        )
        .unwrap();
        let report = f.run();
        assert!(!f.repo.join("CLAUDE.local.md").exists());
        assert!(!f.repo.join(".codex/config.toml").exists());
        assert_eq!(
            report
                .blocked
                .iter()
                .filter(|line| line.contains("Git would not ignore"))
                .count(),
            2
        );
    }

    #[test]
    fn checkout_local_written_files_are_not_staged_by_git_add_all() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        // Inspect the instant a crash would leave a complete staged file behind.
        let root = checkout_root(&f.repo).unwrap();
        let path = Path::new("CLAUDE.local.md");
        let seen = root.read(path, false).unwrap();
        root.apply_with(
            path,
            &seen,
            &with_bytes(&seen, b"private rule".to_vec()),
            crate::rulesync_apply::ApplyOptions {
                allow_symlink: false,
                displaced: None,
                stage_id: None,
                verify_source: Some(&|| {
                    assert!(fs::read_dir(f.repo.join(".git"))?.flatten().any(|entry| {
                        entry
                            .file_name()
                            .to_string_lossy()
                            .starts_with(".wenlan-rules-stage-")
                            && entry.path().join("entry").is_file()
                    }));
                    Ok(false)
                }),
            },
        )
        .unwrap();
        assert!(command(&f.repo, &["add", "-A"]).unwrap().status.success());
        let staged = command(&f.repo, &["diff", "--cached", "--name-only"]).unwrap();
        let staged = String::from_utf8(staged.stdout).unwrap();
        assert!(!staged.contains("CLAUDE.local.md"));
        assert!(!staged.contains(".codex/config.toml"));
    }

    #[test]
    fn checkout_codex_special_rule_text_round_trips_and_revokes() {
        for rule in [
            r"Use \\d+ here.",
            "Use \"\"\" here.",
            "Use ''' here.",
            "Use \\d+, \"\"\", and ''' here.",
            "Put developer_instructions = \"x\" in config.",
            "developer_instructions = \"x\" starts this rule.",
        ] {
            let mut f = Fixture::new();
            f.trust();
            f.approve_rules(crate::rulesync_layers::tests::PROJECT, rule);
            let first = f.run();
            assert!(
                !first
                    .blocked
                    .iter()
                    .any(|line| line.contains("your own settings")),
                "{first:?}"
            );
            let before = fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap();
            assert!(codex_instructions(&before).unwrap().contains(rule));
            let second = f.run();
            assert!(
                !second
                    .blocked
                    .iter()
                    .any(|line| line.contains("shared-edits")),
                "{second:?}"
            );
            assert_eq!(
                fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
                before
            );
            f.project.clear();
            f.run();
            assert!(!f.repo.join("CLAUDE.local.md").exists());
            assert!(!f.repo.join(".codex/config.toml").exists());
        }
    }

    #[test]
    fn checkout_local_files_keep_the_persons_own_lines() {
        let mut f = Fixture::new();
        fs::write(f.repo.join("CLAUDE.local.md"), "Own first.\nOwn last.\n").unwrap();
        f.run();
        f.run();
        let content = fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap();
        assert!(content.starts_with("Own first.\nOwn last.\n\n"));
    }

    #[test]
    fn checkout_local_deleted_claude_rules_are_restored_without_a_shared_edit_notice() {
        for remove_file in [false, true] {
            let mut f = Fixture::new();
            f.run();
            let path = f.repo.join("CLAUDE.local.md");
            if remove_file {
                fs::remove_file(&path).unwrap();
            } else {
                fs::write(&path, "My own line.\n").unwrap();
            }
            let report = f.run();
            assert!(
                report
                    .blocked
                    .iter()
                    .any(|line| line.contains("put the team rules back in")
                        && line.contains("CLAUDE.local.md")),
                "{report:?}"
            );
            assert!(
                !report
                    .blocked
                    .iter()
                    .any(|line| line.contains("shared-edits")),
                "{report:?}"
            );
            let restored = fs::read_to_string(&path).unwrap();
            assert!(restored.contains("Use the approved checklist."));
            if !remove_file {
                assert!(restored.starts_with("My own line.\n"));
            }
        }
    }

    #[test]
    fn checkout_local_deleted_codex_file_is_restored_without_a_shared_edit_notice() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join(".codex/config.toml");
        fs::remove_file(&path).unwrap();
        let report = f.run();
        assert!(
            report
                .blocked
                .iter()
                .any(|line| line.contains("put the team rules back in")
                    && line.contains(".codex/config.toml")),
            "{report:?}"
        );
        assert!(
            !report
                .blocked
                .iter()
                .any(|line| line.contains("shared-edits")),
            "{report:?}"
        );
        assert!(codex_instructions(&fs::read_to_string(path).unwrap())
            .unwrap()
            .contains("Use the approved checklist."));
    }

    #[test]
    fn checkout_local_crlf_claude_file_keeps_line_endings_and_one_block() {
        let mut f = Fixture::new();
        let path = f.repo.join("CLAUDE.local.md");
        fs::write(&path, "My own line.\r\n").unwrap();
        f.run();
        let first = fs::read_to_string(&path).unwrap();
        assert_eq!(first.matches(START.trim_end()).count(), 1);
        assert!(first.contains("My own line.\r\n"));
        assert!(!first.replace("\r\n", "").contains('\n'));
        let report = f.run();
        assert!(
            !report
                .blocked
                .iter()
                .any(|line| line.contains("shared-edits")),
            "{report:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), first);
    }

    #[test]
    fn checkout_local_crlf_claude_file_team_rule_edit_can_be_sent() {
        let mut f = Fixture::new();
        let path = f.repo.join("CLAUDE.local.md");
        fs::write(&path, "My own line.\r\n").unwrap();
        f.run();
        let delivered = fs::read_to_string(&path).unwrap();
        assert!(!delivered.replace("\r\n", "").contains('\n'));
        let edited = delivered.replacen(
            "Use the approved checklist.",
            "Use the revised checklist.",
            1,
        );
        fs::write(&path, &edited).unwrap();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("shared-edits")));
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(answers.waiting.len(), 1);
        let (id, edit) = answers.waiting.iter().next().unwrap();
        assert_eq!(edit.markdown, "Use the revised checklist.\n");
        assert_eq!(edit.files.len(), 1);
        assert!(rulesync_layers::waiting_in_file(
            edit,
            &edit.files[0],
            &f.settings,
            &f.setup.data,
            &f.setup.home
        ));
        let pending = f.pending_team_count();
        f.decide_edit(id.clone());
        assert_eq!(f.pending_team_count(), pending + 1);
        f.run();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert!(answers.waiting.is_empty(), "{:?}", answers.waiting);
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }

    #[test]
    fn checkout_local_crlf_claude_edit_moves_to_a_new_team_revision() {
        let mut f = Fixture::new();
        let path = f.repo.join("CLAUDE.local.md");
        fs::write(&path, "My own line.\r\n").unwrap();
        f.run();
        let delivered = fs::read_to_string(&path).unwrap();
        fs::write(
            &path,
            delivered.replacen(
                "Use the approved checklist.",
                "Use the revised checklist.",
                1,
            ),
        )
        .unwrap();
        f.run();
        let old = rulesync_shared_answers::read(&f.setup.data).unwrap();
        let (old_id, old_edit) = old.waiting.iter().next().unwrap();
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        f.run();
        let content = fs::read_to_string(&path).unwrap();
        assert!(!content.replace("\r\n", "").contains('\n'), "{content:?}");
        assert!(
            content.contains("Use the revised checklist.\r\nNew approved line."),
            "{content:?}"
        );
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(answers.waiting.len(), 1, "{:?}", answers.waiting);
        let (id, edit) = answers.waiting.iter().next().unwrap();
        assert_ne!(id, old_id);
        assert_ne!(edit.revision, old_edit.revision);
        assert_eq!(
            edit.markdown,
            "Use the revised checklist.\nNew approved line.\n"
        );
        let (id, revision) = (id.clone(), edit.revision.clone());
        f.run();
        let again = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(again.waiting.len(), 1, "{:?}", again.waiting);
        assert_eq!(again.waiting[&id].revision, revision);
        let pending = f.pending_team_count();
        f.decide_edit(id.clone());
        assert_eq!(f.pending_team_count(), pending + 1);
    }

    #[test]
    fn checkout_malformed_personal_codex_config_still_delivers_claude_rules() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let codex = f.repo.join(".codex/config.toml");
        let codex_before = fs::read(&codex).unwrap();
        fs::write(f.setup.home.join(".codex/config.toml"), "[projects\nbroken").unwrap();
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        let report = f.run();
        assert!(fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("New approved line."));
        let notice = format!(
            "Wenlan couldn't read your Codex settings in ~/.codex/config.toml, so Codex won't get team rules in {} until that file is fixed.",
            f.repo.file_name().unwrap().to_string_lossy()
        );
        assert_eq!(
            report
                .blocked
                .iter()
                .filter(|line| **line == notice)
                .count(),
            1,
            "{report:?}"
        );
        assert_eq!(fs::read(&codex).unwrap(), codex_before);
    }

    #[test]
    fn checkout_local_files_removed_after_access_is_revoked() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        f.project.clear();
        f.run();
        assert!(!f.repo.join("CLAUDE.local.md").exists());
        assert!(!f.repo.join(".codex/config.toml").exists());
        let exclude =
            fs::read_to_string(git_common_dir(&f.repo).unwrap().join("info/exclude")).unwrap();
        assert!(exclude.contains(EXCLUDE_START));
    }

    /// UX-RULE-SHARE-9: tool sync off takes the team's rules out of a copy
    /// of a repository, though the team still sends them, and the person's
    /// own line stays. With nothing left there is nothing more to do.
    #[test]
    fn ux_rule_share_9_tool_sync_off_takes_the_rules_out_of_a_checkout() {
        let mut f = Fixture::new();
        fs::write(f.repo.join("CLAUDE.local.md"), "My own line.\n\n").unwrap();
        f.trust();
        f.run();
        assert!(f.repo.join(".codex/config.toml").exists());
        let receipt = f.setup.data.join(format!("checkouts/{}.json", f.key));
        fs::write(
            &receipt,
            serde_json::to_vec(&serde_json::json!({"format": 1, "checkout": {
                "repo": f.repo, "files": {}, "skills": {}, "pending": null, "unresolved": [],
                "local_claude": f.claude, "local_codex": f.codex,
                "local_codex_dir_created": f.codex_dir_created
            }}))
            .unwrap(),
        )
        .unwrap();
        let taken = f
            .setup
            .take_out_checkout_rules(&f.settings)
            .expect("the copy holds team rules");
        assert!(taken.blocked.is_empty(), "{taken:?}");
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            "My own line.\n\n"
        );
        assert!(!f.repo.join(".codex/config.toml").exists());
        assert!(f.setup.take_out_checkout_rules(&f.settings).is_none());
    }

    #[test]
    fn rulesync_checkout_broken_claude_marker_does_not_block_codex_revocation() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join("CLAUDE.local.md");
        let broken = fs::read_to_string(&path)
            .unwrap()
            .replace(END, "<!-- broken end -->\n");
        fs::write(&path, &broken).unwrap();
        f.project.clear();
        let report = f.run();
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
        assert!(!f.repo.join(".codex/config.toml").exists());
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("CLAUDE.local.md") && line.contains("still")));
    }

    #[test]
    fn rulesync_checkout_non_utf8_claude_does_not_block_codex_revocation() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let bytes = vec![0xff, 0xfe, 0x00];
        fs::write(f.repo.join("CLAUDE.local.md"), &bytes).unwrap();
        f.project.clear();
        let report = f.run();
        assert_eq!(fs::read(f.repo.join("CLAUDE.local.md")).unwrap(), bytes);
        assert!(!f.repo.join(".codex/config.toml").exists());
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("CLAUDE.local.md") && line.contains("read as text")));
    }

    #[test]
    fn rulesync_checkout_revocation_saves_hand_edits_and_removes_local_rules() {
        let mut f = Fixture::new();
        fs::write(f.repo.join("CLAUDE.local.md"), "My own line.\n\n").unwrap();
        edit_both(&mut f);
        f.run();
        assert_eq!(pending_id(&f).len(), 64);
        f.project.clear();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("were removed from") && line.contains("revoked-local-")));
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            "My own line.\n\n"
        );
        assert!(!f.repo.join(".codex/config.toml").exists());
        let copies = fs::read_dir(f.setup.data.join("checkouts"))
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with("revoked-local-")
            })
            .collect::<Vec<_>>();
        assert_eq!(copies.len(), 2);
        for copy in copies {
            assert!(fs::read_to_string(copy.path())
                .unwrap()
                .contains("Use the revised checklist."));
        }
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .is_empty());
    }

    #[test]
    fn rulesync_checkout_prunes_one_revoked_project_with_another_edit_waiting() {
        let mut f = Fixture::new();
        let mut second = f.project[0].clone();
        second.id = "second-project-layer".into();
        second.markdown = "Other project checklist.\n".into();
        let retained_key = rulesync_layers::key(&second).unwrap();
        let revoked_key = rulesync_layers::key(&f.project[0]).unwrap();
        f.project.push(second);
        f.trust();
        f.run();
        for name in ["CLAUDE.local.md", ".codex/config.toml"] {
            let path = f.repo.join(name);
            let text = fs::read_to_string(&path).unwrap().replacen(
                "Other project checklist.",
                "Use the revised checklist.",
                1,
            );
            fs::write(&path, text).unwrap();
        }
        f.run();
        let mut sample = f.project[0].clone();
        sample.id = "unrelated-personal-example".into();
        let example = format!(
            "\n```md\n{}```\n",
            rulesync_layers::format_layer("Example", &sample).unwrap()
        );
        let claude_path = f.repo.join("CLAUDE.local.md");
        fs::write(
            &claude_path,
            format!("{}{}", fs::read_to_string(&claude_path).unwrap(), example),
        )
        .unwrap();
        f.project.remove(0);
        let authorized = f
            .project
            .iter()
            .map(|layer| (rulesync_layers::key(layer).unwrap(), layer))
            .collect();
        let mut result = report("checkout");
        prune_inaccessible(
            &f.setup,
            &f.repo,
            &f.key,
            &authorized,
            &mut f.claude,
            &mut f.codex,
            &mut f.receipts,
            &mut result,
        )
        .unwrap();
        for name in ["CLAUDE.local.md", ".codex/config.toml"] {
            let content = file_rules(&f.repo, name);
            assert!(!content.contains(&revoked_key));
            assert!(content.contains(&retained_key));
            assert!(content.contains("Use the revised checklist."));
        }
        assert!(fs::read_to_string(claude_path).unwrap().ends_with(&example));
    }

    #[test]
    fn rulesync_checkout_codex_own_settings_survive_a_settled_team_edit() {
        use wenlan_core::team::{self, CredentialKind};
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        let path = f.repo.join(".codex/config.toml");
        let own = format!("{}model = \"custom\"\n", fs::read_to_string(&path).unwrap());
        fs::write(&path, &own).unwrap();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("your own settings")));
        assert_eq!(fs::read_to_string(&path).unwrap(), own);
        f.decide_edit(id);
        let team_path = f.settings.with_file_name(team::TEAM_FILE);
        let proposals = rulesync_team::pending_proposals(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
        )
        .unwrap();
        rulesync_team::decide_proposal(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
            &proposals[0].id,
            true,
        )
        .unwrap();
        f.project = rulesync_team::load_project_layers(&f.settings).unwrap();
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("your own settings")));
        assert_eq!(fs::read_to_string(&path).unwrap(), own);
        f.project.clear();
        let report = f.run();
        let after = fs::read_to_string(&path).unwrap();
        assert!(after.contains("model = \"custom\""));
        assert!(!after.contains("developer_instructions"));
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("were removed from") && line.contains("revoked-local-")));
    }

    #[test]
    fn rulesync_checkout_revocation_finds_the_real_codex_key_and_keeps_own_lines() {
        // A commented copy of the key does not hide the real one: revocation
        // removes only the managed key and keeps the person's own lines.
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join(".codex/config.toml");
        let original = fs::read_to_string(&path).unwrap();
        let own = "# developer_instructions = \"\"\"\nmodel = \"custom\"\n# keep this comment\n";
        let altered = original.replacen(
            "developer_instructions = ",
            &format!("{own}developer_instructions = "),
            1,
        );
        assert!(toml::from_str::<toml::Value>(&altered).is_ok());
        fs::write(&path, &altered).unwrap();
        f.project.clear();
        f.run();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{CODEX_HEADER}{own}")
        );
    }

    #[test]
    fn rulesync_checkout_revocation_refuses_a_key_spelling_hidden_by_personal_text() {
        // The personal string first holds a different quoted value, then an exact
        // copy of the managed value: each must be refused by its own check.
        for exact_copy in [false, true] {
            let mut f = Fixture::new();
            f.trust();
            f.run();
            let path = f.repo.join(".codex/config.toml");
            let original = fs::read_to_string(&path).unwrap();
            let key = "developer_instructions = ";
            let value = &original[codex_value_range(&original).unwrap()];
            let hidden = if exact_copy {
                format!("'''{key}{value}'''")
            } else {
                format!("'{key}\"z\"'")
            };
            let altered = original.replacen(
                key,
                &format!("label = {hidden}\n\"developer_instructions\" = "),
                1,
            );
            assert!(toml::from_str::<toml::Value>(&altered).is_ok());
            fs::write(&path, &altered).unwrap();
            let receipt = f.codex.clone();
            f.project.clear();
            let result = f.run();
            assert_eq!(fs::read_to_string(&path).unwrap(), altered);
            assert_eq!(f.codex, receipt);
            assert!(result
                .blocked
                .iter()
                .any(|line| line.contains("team rules are still")
                    && line.contains("remove the developer_instructions key")));
        }
    }

    #[test]
    fn checkout_local_block_hand_edit_is_kept_and_reported() {
        let mut f = Fixture::new();
        f.run();
        let path = f.repo.join("CLAUDE.local.md");
        let content = fs::read_to_string(&path)
            .unwrap()
            .replace("Use the approved checklist.", "Use my checklist.");
        fs::write(&path, &content).unwrap();
        let report = f.run();
        assert_eq!(fs::read_to_string(path).unwrap(), content);
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("shared-edits")));
    }

    #[test]
    fn checkout_local_files_without_a_receipt_are_left_for_review() {
        let mut f = Fixture::new();
        f.trust();
        let rules = local_text(&f.project).unwrap();
        let claude = format!("{START}{rules}{END}My later edit.\n");
        fs::write(f.repo.join("CLAUDE.local.md"), &claude).unwrap();
        fs::create_dir(f.repo.join(".codex")).unwrap();
        let codex = format!(
            "{CODEX_HEADER}developer_instructions = {}\n",
            toml::Value::String(rules)
        );
        fs::write(f.repo.join(".codex/config.toml"), &codex).unwrap();
        let report = f.run();
        assert_eq!(
            report
                .blocked
                .iter()
                .filter(|line| line.contains("shared-edits"))
                .count(),
            2
        );
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
    }

    /// UX-RULE-SHARE-9: a locked block is put back only against what Wenlan
    /// has on record; a file it never wrote is left for review as it is.
    #[test]
    fn checkout_local_locked_block_without_a_record_is_left_alone() {
        let mut f = Fixture::new();
        f.with_a_locked_rule();
        let mut f = Fixture {
            claude: None,
            codex: None,
            ..f
        };
        let rules = local_text(&f.project)
            .unwrap()
            .replace("never push to main", "push when sure");
        let claude = format!("{START}{rules}{END}");
        fs::write(f.repo.join("CLAUDE.local.md"), &claude).unwrap();
        let report = f.run();
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert!(!report.message.contains("locked rules"), "{report:?}");
    }

    #[test]
    fn checkout_local_exclude_uses_the_linked_worktree_common_dir() {
        let mut f = Fixture::new();
        assert!(command(
            &f.repo,
            &[
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.com",
                "commit",
                "--allow-empty",
                "-m",
                "init"
            ]
        )
        .unwrap()
        .status
        .success());
        let linked = f._temp.path().join("linked");
        assert!(command(
            &f.repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "linked",
                linked.to_str().unwrap()
            ]
        )
        .unwrap()
        .status
        .success());
        f.repo = linked;
        f.trust();
        f.run();
        let common = git_common_dir(&f.repo).unwrap();
        assert!(fs::read_to_string(common.join("info/exclude"))
            .unwrap()
            .contains(".codex/config.toml"));
        let sibling = f._temp.path().join("sibling");
        assert!(command(
            &f.repo,
            &[
                "worktree",
                "add",
                "--quiet",
                "-b",
                "sibling",
                sibling.to_str().unwrap()
            ]
        )
        .unwrap()
        .status
        .success());
        f.repo = sibling;
        f.run();
        let exclude = fs::read_to_string(common.join("info/exclude")).unwrap();
        assert!(exclude.contains("CLAUDE.local.md"));
        assert!(exclude.contains(".codex/config.toml"));
    }

    fn pending_id(f: &Fixture) -> String {
        let answers = crate::rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(answers.waiting.len(), 1);
        assert_eq!(answers.waiting.values().next().unwrap().files.len(), 2);
        answers.waiting.keys().next().unwrap().clone()
    }

    fn refuse_sent(f: &Fixture, id: &str) {
        let proposal = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits[id]
            .proposal
            .clone();
        crate::rulesync_routes::reopen_edits_after_old_host_refusal_at(
            &f.setup,
            &f.settings,
            &[proposal],
        )
        .unwrap();
    }

    fn edit_both(f: &mut Fixture) -> (String, String) {
        f.trust();
        f.run();
        let claude = f.repo.join("CLAUDE.local.md");
        let codex = f.repo.join(".codex/config.toml");
        let claude_edited = fs::read_to_string(&claude).unwrap().replacen(
            "Use the approved checklist.",
            "Use the revised checklist.",
            1,
        );
        let codex_edited = fs::read_to_string(&codex).unwrap().replacen(
            "Use the approved checklist.",
            "Use the revised checklist.",
            1,
        );
        fs::write(claude, &claude_edited).unwrap();
        fs::write(codex, &codex_edited).unwrap();
        assert!(!codex_unmanaged_changed(
            &codex_edited,
            f.codex.as_deref().unwrap()
        ));
        (claude_edited, codex_edited)
    }

    fn proposal_kind(
        folder: &Path,
        id: &str,
    ) -> Option<wenlan_core::shared_space::version::AuthorKind> {
        for entry in fs::read_dir(folder).ok()?.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(kind) = proposal_kind(&path, id) {
                    return Some(kind);
                }
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with(id))
            {
                let bytes = fs::read(&path).ok()?;
                let name = path.file_name()?.to_str()?;
                if let Ok(version) = wenlan_core::shared_space::version::parse(name, &bytes) {
                    return Some(version.meta.author.kind);
                }
            }
        }
        None
    }

    fn file_rules(repo: &Path, name: &str) -> String {
        let content = fs::read_to_string(repo.join(name)).unwrap();
        if name == ".codex/config.toml" {
            codex_instructions(&content).unwrap()
        } else {
            content
        }
    }

    #[test]
    fn rulesync_checkout_team_hand_edit_waits_for_a_write_holder_and_restores_on_rejection() {
        use wenlan_core::team::{self, CredentialKind};
        let mut f = Fixture::new();
        let (claude, codex) = edit_both(&mut f);
        assert!(f
            .run()
            .blocked
            .iter()
            .any(|line| line.contains("shared-edits")));
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        let id = pending_id(&f);
        crate::rulesync_routes::decide_shared_edit_at(
            &f.setup,
            &f.settings,
            wenlan_types::rulesync::SharedEditDecisionRequest { id, send: true },
        )
        .unwrap();
        let team_path = f.settings.with_file_name(team::TEAM_FILE);
        let proposals = rulesync_team::pending_proposals(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
        )
        .unwrap();
        assert_eq!(proposals.len(), 1);
        assert_eq!(
            proposal_kind(&f.setup.data, &proposals[0].id),
            Some(wenlan_core::shared_space::version::AuthorKind::Unknown)
        );
        rulesync_team::decide_proposal(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
            &proposals[0].id,
            false,
        )
        .unwrap();
        f.project = rulesync_team::load_project_layers(&f.settings).unwrap();
        f.run_as(false);
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        let report = f.run();
        assert!(report
            .notice_codes
            .contains(&Code::SharedRuleRejected.into()));
        assert!(!fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("revised checklist"));
        assert!(!fs::read_to_string(f.repo.join(".codex/config.toml"))
            .unwrap()
            .contains("revised checklist"));
    }

    #[test]
    fn rulesync_checkout_write_holder_applies_their_team_hand_edit_after_person_and_write_holder_confirm(
    ) {
        use wenlan_core::team::{self, CredentialKind};
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        crate::rulesync_routes::decide_shared_edit_at(
            &f.setup,
            &f.settings,
            wenlan_types::rulesync::SharedEditDecisionRequest { id, send: true },
        )
        .unwrap();
        let team_path = f.settings.with_file_name(team::TEAM_FILE);
        let proposals = rulesync_team::pending_proposals(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
        )
        .unwrap();
        assert_eq!(proposals.len(), 1);
        rulesync_team::decide_proposal(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
            &proposals[0].id,
            true,
        )
        .unwrap();
        f.project = rulesync_team::load_project_layers(&f.settings).unwrap();
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the revised checklist.\nNew approved line.\n",
        );
        let report = f.run();
        assert!(
            report
                .blocked
                .iter()
                .all(|line| !line.contains("Your edits")),
            "{report:?}"
        );
        assert!(fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("New approved line."));
        assert!(fs::read_to_string(f.repo.join(".codex/config.toml"))
            .unwrap()
            .contains("New approved line."));
    }

    #[test]
    fn rulesync_checkout_old_host_refusal_returns_edit_to_waiting() {
        let mut f = Fixture::new();
        let (claude, codex) = edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.decide_edit(id.clone());
        f.run();
        let state_path = f.setup.data.join(format!("checkouts/{}.json", f.key));
        let mut state: serde_json::Value =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        state["checkout"]["shared_rule_proposals"] = serde_json::to_value(&f.receipts).unwrap();
        fs::write(&state_path, serde_json::to_vec(&state).unwrap()).unwrap();
        fs::write(f.setup.data.join("checkouts/incompatible.json"), b"{}").unwrap();
        assert_eq!(f.pending_team_count(), 1);
        let refused = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits[&id]
            .proposal
            .clone();
        crate::rulesync_routes::reopen_edits_after_old_host_refusal_at(
            &f.setup,
            &f.settings,
            &[refused],
        )
        .unwrap();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        let state: serde_json::Value =
            serde_json::from_slice(&fs::read(&state_path).unwrap()).unwrap();
        assert!(state["checkout"]["shared_rule_proposals"]
            .as_object()
            .is_none_or(|map| map.is_empty()));
        f.receipts.clear();
        assert!(answers.waiting.contains_key(&id));
        assert!(answers.answered_edits.is_empty());
        assert!(answers.answers.is_empty());
        assert_eq!(f.pending_team_count(), 0);
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        assert!(f
            .run()
            .blocked
            .iter()
            .any(|line| line.contains("shared-edits")));
        assert_eq!(f.pending_team_count(), 0);
        f.decide_edit(id);
        assert_eq!(f.pending_team_count(), 1);
        let team_path = f.settings.with_file_name(wenlan_core::team::TEAM_FILE);
        let proposals = rulesync_team::pending_proposals(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            wenlan_core::team::CredentialKind::BrowserSession,
        )
        .unwrap();
        rulesync_team::decide_proposal(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            wenlan_core::team::CredentialKind::BrowserSession,
            &proposals[0].id,
            true,
        )
        .unwrap();
        f.project = rulesync_team::load_project_layers(&f.settings).unwrap();
        f.run();
        assert!(fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("revised checklist"));
    }

    #[test]
    fn rulesync_checkout_refused_edit_can_be_reconfirmed_then_rejected() {
        use wenlan_core::team::{self, CredentialKind};
        let mut f = Fixture::new();
        let (claude, codex) = edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.decide_edit(id.clone());
        refuse_sent(&f, &id);
        f.receipts.clear();
        f.decide_edit(id);
        let team_path = f.settings.with_file_name(team::TEAM_FILE);
        let proposals = rulesync_team::pending_proposals(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
        )
        .unwrap();
        assert_eq!(proposals.len(), 1);
        rulesync_team::decide_proposal(
            &team_path,
            &f.settings,
            crate::rulesync_layers::tests::PROJECT,
            &f.writer.id,
            CredentialKind::BrowserSession,
            &proposals[0].id,
            false,
        )
        .unwrap();
        f.project = rulesync_team::load_project_layers(&f.settings).unwrap();
        f.run_as(false);
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        let report = f.run();
        assert!(report
            .notice_codes
            .contains(&Code::SharedRuleRejected.into()));
        assert!(!fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("revised checklist"));
    }

    #[test]
    fn rulesync_checkout_changed_edit_is_offered_again_after_refusal() {
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.decide_edit(id.clone());
        f.run();
        assert!(!f.receipts.is_empty(), "sync records the confirmed edit");
        for name in ["CLAUDE.local.md", ".codex/config.toml"] {
            let path = f.repo.join(name);
            fs::write(
                &path,
                fs::read_to_string(&path)
                    .unwrap()
                    .replace("revised checklist", "newer checklist"),
            )
            .unwrap();
        }
        refuse_sent(&f, &id);
        f.run();
        let new_id = pending_id(&f);
        assert_ne!(new_id, id);
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting[&new_id]
            .markdown
            .contains("newer checklist"));
        f.decide_edit(new_id);
    }

    #[test]
    fn rulesync_checkout_refusal_reopens_only_live_files() {
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.decide_edit(id.clone());
        let proposal = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits[&id]
            .proposal
            .clone();
        fs::remove_file(f.repo.join("CLAUDE.local.md")).unwrap();
        crate::rulesync_routes::reopen_edits_after_old_host_refusal_at(
            &f.setup,
            &f.settings,
            &[proposal],
        )
        .unwrap();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(
            answers.waiting[&id].files,
            vec![alias(&f.key, ".codex/config.toml").display().to_string()]
        );
        f.decide_edit(id);
    }

    #[test]
    fn rulesync_checkout_failed_proposal_retirement_keeps_sent_edit_retryable() {
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.decide_edit(id.clone());
        let sent = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits[&id]
            .clone();
        let original = fs::read(&sent.proposal_path).unwrap();
        fs::remove_file(&sent.proposal_path).unwrap();
        fs::create_dir(&sent.proposal_path).unwrap();
        assert!(
            crate::rulesync_routes::reopen_edits_after_old_host_refusal_at(
                &f.setup,
                &f.settings,
                std::slice::from_ref(&sent.proposal)
            )
            .is_err()
        );
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert!(answers.sent_edits.contains_key(&id));
        assert!(!answers.waiting.contains_key(&id));
        fs::remove_dir(&sent.proposal_path).unwrap();
        fs::write(&sent.proposal_path, original).unwrap();
        crate::rulesync_routes::reopen_edits_after_old_host_refusal_at(
            &f.setup,
            &f.settings,
            std::slice::from_ref(&sent.proposal),
        )
        .unwrap();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert!(!answers.sent_edits.contains_key(&id));
        assert!(answers.waiting.contains_key(&id));
        assert!(!sent.proposal_path.exists());
    }

    #[test]
    fn rulesync_checkout_changed_sent_edit_blocks_only_its_file() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join("CLAUDE.local.md");
        let first = fs::read_to_string(&path).unwrap().replacen(
            "Use the approved checklist.",
            "First edit.",
            1,
        );
        fs::write(&path, first).unwrap();
        f.run();
        let id = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .keys()
            .next()
            .unwrap()
            .clone();
        f.decide_edit(id);
        f.run();
        let latest = fs::read_to_string(&path)
            .unwrap()
            .replace("First edit.", "Second edit.");
        fs::write(&path, &latest).unwrap();
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        let report = f.run();
        assert_eq!(
            report
                .blocked
                .iter()
                .filter(|line| line.contains("CLAUDE.local.md") && line.contains("shared-edits"))
                .count(),
            1,
            "{report:?}"
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), latest);
        assert!(codex_instructions(
            &fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap()
        )
        .unwrap()
        .contains("New approved line."));
    }

    #[test]
    fn rulesync_checkout_rebase_error_in_one_file_allows_other_file_to_update() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join("CLAUDE.local.md");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap().replacen(
                "Use the approved checklist.",
                "First project edit.",
                1,
            ),
        )
        .unwrap();
        f.run();
        let sent = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .keys()
            .next()
            .unwrap()
            .clone();
        f.decide_edit(sent);
        f.run();
        // A later edit waits while the sent one is reviewed, and then the
        // sent edit is changed again in this file.
        fs::write(
            &path,
            fs::read_to_string(&path)
                .unwrap()
                .replace("First project edit.", "Waiting project edit."),
        )
        .unwrap();
        f.run();
        let changed = fs::read_to_string(&path)
            .unwrap()
            .replace("Waiting project edit.", "Changed sent edit.");
        fs::write(&path, &changed).unwrap();
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        let report = f.run();
        assert!(
            report
                .blocked
                .iter()
                .any(|line| line.contains("CLAUDE.local.md")),
            "{report:?}"
        );
        // The file that cannot be rebased is left exactly as it is; the
        // other file of the same checkout still gets the approved rules.
        assert_eq!(fs::read_to_string(&path).unwrap(), changed);
        assert!(file_rules(&f.repo, ".codex/config.toml").contains("New approved line."));
    }

    #[test]
    fn rulesync_checkout_broken_wrapper_during_rebase_does_not_block_codex() {
        let mut f = Fixture::new();
        f.trust();
        f.run();
        let path = f.repo.join("CLAUDE.local.md");
        fs::write(
            &path,
            fs::read_to_string(&path).unwrap().replacen(
                "Use the approved checklist.",
                "Waiting team edit.",
                1,
            ),
        )
        .unwrap();
        f.run();
        let broken = fs::read_to_string(&path)
            .unwrap()
            .replace(END, "<!-- damaged checkout end -->\n");
        fs::write(&path, &broken).unwrap();
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        f.run();
        assert_eq!(fs::read_to_string(&path).unwrap(), broken);
        assert!(file_rules(&f.repo, ".codex/config.toml").contains("New approved line."));
    }

    #[test]
    fn rulesync_checkout_sent_edit_survives_changed_or_missing_file() {
        let mut f = Fixture::new();
        f.run();
        let path = f.repo.join("CLAUDE.local.md");
        let edited = fs::read_to_string(&path).unwrap().replacen(
            "Use the approved checklist.",
            "Use my checklist.",
            1,
        );
        fs::write(&path, edited).unwrap();
        f.run();
        let id = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .keys()
            .next()
            .unwrap()
            .clone();
        f.decide_edit(id.clone());
        let proposal_path = rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits[&id]
            .proposal_path
            .clone();
        fs::write(
            &path,
            fs::read_to_string(&path)
                .unwrap()
                .replace("my checklist", "another checklist"),
        )
        .unwrap();
        rulesync_layers::refresh_answers(&f.settings, &f.setup.data, &f.setup.home).unwrap();
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits
            .contains_key(&id));
        assert!(proposal_path.exists());
        fs::remove_file(path).unwrap();
        rulesync_layers::refresh_answers(&f.settings, &f.setup.data, &f.setup.home).unwrap();
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .sent_edits
            .contains_key(&id));
        assert!(proposal_path.exists());
    }

    #[test]
    fn rulesync_checkout_waiting_edit_rebases_only_on_person_sync() {
        let mut f = Fixture::new();
        let (claude, codex) = edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        f.run_as(false);
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        assert_eq!(pending_id(&f), id);
        f.run();
        assert_ne!(pending_id(&f), id);
        assert!(fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("New approved line."));
    }

    /// A hand edit still waiting when an older release's files are
    /// rewritten keeps its id and stays in both files.
    #[test]
    fn rulesync_checkout_waiting_edit_survives_the_own_rules_win_rewrite() {
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.as_an_older_release_wrote_them();
        f.run();
        assert_eq!(pending_id(&f), id);
        f.assert_own_rules_win(Some("Use the revised checklist."));
        assert_eq!(f.pending_team_count(), 0);
    }

    #[test]
    fn rulesync_checkout_rebase_merges_identical_waiting_edits_from_two_repos() {
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let first = (
            f.repo.clone(),
            f.key.clone(),
            f.claude.take(),
            f.codex.take(),
            std::mem::take(&mut f.receipts),
        );
        let second = f._temp.path().join("second-repo");
        fs::create_dir(&second).unwrap();
        assert!(command(&second, &["init", "--quiet"])
            .unwrap()
            .status
            .success());
        assert!(command(
            &second,
            &[
                "remote",
                "add",
                "origin",
                crate::rulesync_layers::tests::REMOTE
            ]
        )
        .unwrap()
        .status
        .success());
        f.key = wenlan_core::rulesync_personal::fingerprint(&second).unwrap();
        let mut state: serde_json::Value = serde_json::from_slice(
            &fs::read(f.setup.data.join(format!("checkouts/{}.json", first.1))).unwrap(),
        )
        .unwrap();
        state["checkout"]["repo"] = serde_json::to_value(&second).unwrap();
        fs::write(
            f.setup.data.join(format!("checkouts/{}.json", f.key)),
            serde_json::to_vec(&state).unwrap(),
        )
        .unwrap();
        f.repo = second;
        edit_both(&mut f);
        f.run();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        let old_id = answers.waiting.keys().next().unwrap().clone();
        assert_eq!(answers.waiting[&old_id].files.len(), 4);
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nNew approved line.\n",
        );
        f.run();
        f.repo = first.0;
        f.key = first.1;
        f.claude = first.2;
        f.codex = first.3;
        f.receipts = first.4;
        f.trust();
        f.run();
        let answers = rulesync_shared_answers::read(&f.setup.data).unwrap();
        assert_eq!(answers.waiting.len(), 1);
        assert_eq!(answers.waiting.values().next().unwrap().files.len(), 4);
    }

    #[test]
    fn rulesync_checkout_codex_rebase_checks_trust_and_tracking_first() {
        let home = tempfile::tempdir().unwrap();
        temp_env::with_vars(
            [
                ("HOME", Some(home.path().to_str().unwrap())),
                ("XDG_CONFIG_HOME", None),
                ("GIT_TRACE_REFS", None),
                ("GIT_TEMPLATE_DIR", None),
                ("GIT_CONFIG_COUNT", None),
                ("GIT_CONFIG_PARAMETERS", None),
                ("GIT_EXEC_PATH", None),
                ("GIT_TRACE_FSMONITOR", None),
                ("GIT_TRACE_SHALLOW", None),
                ("GIT_CONFIG_GLOBAL", Some("/dev/null")),
                ("GIT_CONFIG_NOSYSTEM", Some("1")),
                ("GIT_DIR", None),
                ("GIT_WORK_TREE", None),
                ("GIT_INDEX_FILE", None),
                ("GIT_COMMON_DIR", None),
                ("GIT_OBJECT_DIRECTORY", None),
                ("GIT_TRACE", None),
                ("GIT_TRACE2", None),
                ("GIT_TRACE2_EVENT", None),
                ("GIT_TRACE2_PERF", None),
                ("GIT_TRACE_SETUP", None),
                ("GIT_TRACE_PERFORMANCE", None),
                ("GIT_TRACE_PACKET", None),
                ("GIT_TRACE_PACK_ACCESS", None),
                ("GIT_TRACE_CURL", None),
            ],
            || {
                let f = Fixture::new();
                fs::write(f.repo.join(".git/index"), b"broken index").unwrap();
                let error = tracked(&f.repo, "CLAUDE.local.md").unwrap_err().to_string();
                assert!(error.contains(&f.repo.display().to_string()), "{error}");
                let error = excluded(&f.repo, "").unwrap_err().to_string();
                assert!(error.contains(&f.repo.display().to_string()), "{error}");
                let mut report = crate::rulesync_routes::report("Project rules");
                let mut prior = None;
                assert!(
                    sync_project_claude(&f.repo, "new rules", &mut prior, &mut report).is_err()
                );
                assert!(!f.repo.join("CLAUDE.local.md").exists());
                for tracked_file in [false, true] {
                    let mut f = Fixture::new();
                    let (_, codex) = edit_both(&mut f);
                    f.run();
                    if tracked_file {
                        assert!(command(&f.repo, &["add", "-f", ".codex/config.toml"])
                            .unwrap()
                            .status
                            .success());
                    } else {
                        fs::remove_file(f.setup.home.join(".codex/config.toml")).unwrap();
                    }
                    f.approve_rules(
                        crate::rulesync_layers::tests::PROJECT,
                        "Use the approved checklist.\nNew approved line.\n",
                    );
                    f.run();
                    assert_eq!(
                        fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
                        codex
                    );
                }
            },
        );
    }

    #[test]
    fn rulesync_checkout_new_team_revision_refuses_old_confirmation_and_keeps_edit() {
        let mut f = Fixture::new();
        let (claude, codex) = edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        f.approve_rules(
            crate::rulesync_layers::tests::PROJECT,
            "Use the approved checklist.\nAnother approved line.\n",
        );
        let error = crate::rulesync_routes::decide_shared_edit_at(
            &f.setup,
            &f.settings,
            wenlan_types::rulesync::SharedEditDecisionRequest {
                id: id.clone(),
                send: true,
            },
        )
        .unwrap_err();
        assert!(matches!(
            error,
            crate::error::ServerError::Structured { status, body }
                if status == axum::http::StatusCode::CONFLICT
                    && body["code"] == wenlan_types::rulesync::SHARED_EDIT_STALE_REVISION_CODE
        ));
        assert!(rulesync_shared_answers::read(&f.setup.data)
            .unwrap()
            .waiting
            .contains_key(&id));
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        let report = f.run();
        assert!(report
            .blocked
            .iter()
            .any(|line| line.contains("shared-edits")));
        for name in ["CLAUDE.local.md", ".codex/config.toml"] {
            let content = file_rules(&f.repo, name);
            assert!(content.contains("Use the revised checklist.\nAnother approved line."));
        }
        let new_id = pending_id(&f);
        assert_ne!(new_id, id);
        assert_eq!(
            rulesync_shared_answers::read(&f.setup.data)
                .unwrap()
                .waiting[&new_id]
                .markdown,
            "Use the revised checklist.\nAnother approved line.\n"
        );
        f.decide_edit(new_id);
    }

    #[test]
    fn rulesync_checkout_declined_shared_edit_restores_approved_lines_on_person_sync() {
        let mut f = Fixture::new();
        let (claude, codex) = edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        crate::rulesync_routes::decide_shared_edit_at(
            &f.setup,
            &f.settings,
            wenlan_types::rulesync::SharedEditDecisionRequest { id, send: false },
        )
        .unwrap();
        f.run_as(false);
        assert_eq!(
            fs::read_to_string(f.repo.join("CLAUDE.local.md")).unwrap(),
            claude
        );
        assert_eq!(
            fs::read_to_string(f.repo.join(".codex/config.toml")).unwrap(),
            codex
        );
        let report = f.run();
        assert!(report
            .notice_codes
            .contains(&Code::SharedRuleRejected.into()));
        assert!(!fs::read_to_string(f.repo.join("CLAUDE.local.md"))
            .unwrap()
            .contains("revised checklist"));
        assert!(!fs::read_to_string(f.repo.join(".codex/config.toml"))
            .unwrap()
            .contains("revised checklist"));
    }

    #[test]
    fn rulesync_checkout_stale_shared_edit_cannot_be_sent() {
        let mut f = Fixture::new();
        edit_both(&mut f);
        f.run();
        let id = pending_id(&f);
        fs::write(f.repo.join("CLAUDE.local.md"), f.claude.as_deref().unwrap()).unwrap();
        let answer = crate::rulesync_routes::decide_shared_edit_at(
            &f.setup,
            &f.settings,
            wenlan_types::rulesync::SharedEditDecisionRequest { id, send: true },
        );
        assert!(answer.is_err());
    }
}
