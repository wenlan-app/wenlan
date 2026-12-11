//! What Wenlan itself writes into a tool's own rule file, besides the rules
//! the person keeps in shared rules: the general tool rules until the page
//! rules move, the part of rules for one project (UX-SKILL-38) always, the
//! pointer to remembered facts (UX-MEM-8) always, and last the team part:
//! the Everywhere rules of each team this person is on and keeps on here
//! (UX-RULE-SHARE-3).
//!
//! Every writer of a tool file and every plan or signature over one takes a
//! [`ToolFileLines`]. Its lines are private and only built here from the
//! library as it stands, so no caller can hand a writer an empty list and
//! drop the part of rules for one project by mistake.

use std::ops::Deref;
use std::path::Path;

use wenlan_core::db::MemoryDB;
use wenlan_core::skill_grow;
use wenlan_types::SkillLine;

use super::{db_and_page_root, general_lines, space_part_now, OwnRulePages};
use crate::error::ServerError;
use crate::state::SharedState;

/// For a comparison of the person's own text only, never written to a
/// file: what they wrote before and after an edit, with nothing generated.
pub(crate) const AUTHORED_ONLY: &[String] = &[];

/// Serialized as the plain list, so a plan signature is the same as before.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(transparent)]
pub(crate) struct ToolFileLines(Vec<String>);

impl ToolFileLines {
    /// The lines as the library stands now. Before the move these are the
    /// general rules; after it page rules and confirmed preferences reach
    /// tools from shared rules, so only the part of rules for one project
    /// is left.
    pub(crate) async fn now(state: &SharedState) -> Result<Self, ServerError> {
        let (db, page_root) = db_and_page_root(state).await?;
        Self::read(&db, page_root.as_deref()).await
    }

    /// [`Self::now`] from the library and its page folder.
    pub(crate) async fn read(db: &MemoryDB, page_root: Option<&Path>) -> Result<Self, ServerError> {
        let merged =
            tokio::task::spawn_blocking(crate::rulesync_routes::personal_rules::page_rules_merged)
                .await
                .map_err(|error| ServerError::Internal(error.to_string()))??;
        let general = if merged {
            Vec::new()
        } else {
            let own = OwnRulePages::load(db, page_root).await?;
            general_lines(db, &own, None, true)
                .await?
                .into_iter()
                .map(|(_, line)| line)
                .collect()
        };
        let (space_part, _) = space_part_now(db, page_root).await?;
        let team_part = crate::rulesync_layers::team_part_now().await;
        Ok(Self::from_parts(
            merged,
            &general,
            space_part.as_deref(),
            team_part.as_deref(),
        ))
    }

    /// The lines from parts already read: `general` is ignored once the page
    /// rules moved (`merged`).
    pub(super) fn from_parts(
        merged: bool,
        general: &[SkillLine],
        space_part: Option<&str>,
        team_part: Option<&str>,
    ) -> Self {
        let mut lines = if merged {
            Vec::new()
        } else {
            skill_grow::tool_rules(general)
        };
        lines.extend(space_part.map(skill_grow::space_part_entry));
        lines.push(skill_grow::memory_pointer_entry());
        lines.extend(team_part.map(skill_grow::team_part_entry));
        Self(lines)
    }

    /// Nothing generated. Only for a route that writes no generated line: a
    /// Restore, which puts files back as they were, or a setup with no
    /// library on this computer.
    pub(crate) fn nothing_generated() -> Self {
        Self(Vec::new())
    }

    /// The lines a tool file still gets once the page rules have moved:
    /// only the part of rules for one project, the pointer to remembered
    /// facts and the team part, which are no page rules.
    pub(crate) fn after_move(&self) -> Self {
        let (_, part) = skill_grow::split_space_part(&self.0);
        let pointer =
            skill_grow::memory_pointer(&self.0).map(|_| skill_grow::memory_pointer_entry());
        let team = skill_grow::team_part(&self.0);
        Self(
            part.map(skill_grow::space_part_entry)
                .into_iter()
                .chain(pointer)
                .chain(team.map(skill_grow::team_part_entry))
                .collect(),
        )
    }

    /// True when no general tool rule is generated: there may still be the
    /// part of rules for one project.
    pub(crate) fn page_lines_empty(&self) -> bool {
        skill_grow::split_space_part(&self.0).0.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn from_lines(lines: Vec<String>) -> Self {
        Self(lines)
    }
}

/// Test lines from a plain list.
#[cfg(test)]
pub(crate) fn tfl(lines: &[String]) -> ToolFileLines {
    ToolFileLines(lines.to_vec())
}

impl Deref for ToolFileLines {
    type Target = [String];

    fn deref(&self) -> &[String] {
        &self.0
    }
}

/// Second review of UX-SKILL-38: every writer once took a plain list, and
/// three passed an empty one, which dropped the part of rules for one
/// project. Writers now take [`ToolFileLines`]; this keeps a plain empty
/// list from coming back at a call that builds a tool file's text.
#[cfg(test)]
mod drift_guard {
    fn sources(dir: &std::path::Path, out: &mut Vec<(std::path::PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if path.is_dir() {
                if name != "tests" {
                    sources(&path, out);
                }
            } else if name.ends_with(".rs") && !name.ends_with("_test.rs") && name != "tests.rs" {
                out.push((path.clone(), std::fs::read_to_string(&path).unwrap()));
            }
        }
    }

    /// The text of the call that starts at `open` (just past its "("),
    /// up to the matching ")".
    fn call_args(text: &str, open: usize) -> &str {
        let mut depth = 1;
        for (offset, ch) in text[open..].char_indices() {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return &text[open..open + offset];
                    }
                }
                _ => {}
            }
        }
        &text[open..]
    }

    #[test]
    fn ux_skill_38_no_writer_gets_a_plain_empty_list() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &mut files);
        let mut found = Vec::new();
        for (path, text) in &files {
            // Only the code before the file's own inline tests; a test
            // module kept in its own file ("mod tests;") is skipped by name.
            let cut = text
                .match_indices("#[cfg(test)]\nmod ")
                .map(|(at, _)| at)
                .find(|&at| {
                    text[at..]
                        .lines()
                        .nth(1)
                        .is_some_and(|line| line.ends_with('{'))
                })
                .unwrap_or(text.len());
            let text = &text[..cut];
            for call in [
                "rule_text(",
                "base_rule_text(",
                "Kind::rule(",
                "sync_for_caller(",
            ] {
                for (at, _) in text.match_indices(call) {
                    let args = call_args(text, at + call.len());
                    if args.contains("&[]") || args.contains("Vec::new()") {
                        found.push(format!("{}: {call}{args})", path.display()));
                    }
                }
            }
        }
        assert!(
            found.is_empty(),
            "pass ToolFileLines (or AUTHORED_ONLY for a comparison): {found:#?}"
        );
    }

    /// The two ways to say "no generated lines" are allowed only where they
    /// have been checked: a preview or a comparison of the person's own text.
    /// A new use is a new write site to review, then add here.
    #[test]
    fn ux_skill_38_empty_lines_only_at_checked_sites() {
        const ALLOWED: &[(&str, &str, usize)] = &[
            ("rulesync_routes.rs", "nothing_generated()", 5),
            ("rulesync_routes.rs", "AUTHORED_ONLY", 6),
            ("personal_rules.rs", "AUTHORED_ONLY", 3),
            ("skill_grow.rs", "AUTHORED_ONLY", 1),
            ("web_suggestions.rs", "nothing_generated()", 1),
        ];
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        sources(&root, &mut files);
        let mut found = Vec::new();
        for (path, text) in &files {
            let name = path.file_name().unwrap().to_string_lossy();
            if name == "tool_file_lines.rs" {
                continue;
            }
            let cut = text
                .match_indices("#[cfg(test)]\nmod ")
                .map(|(at, _)| at)
                .find(|&at| {
                    text[at..]
                        .lines()
                        .nth(1)
                        .is_some_and(|line| line.ends_with('{'))
                })
                .unwrap_or(text.len());
            for needle in ["nothing_generated()", "AUTHORED_ONLY"] {
                let count = text[..cut].matches(needle).count();
                let allowed = ALLOWED
                    .iter()
                    .find(|(file, call, _)| *file == name && *call == needle)
                    .map_or(0, |(_, _, count)| *count);
                if count != allowed {
                    found.push(format!("{name}: {needle} {count}, allowed {allowed}"));
                }
            }
        }
        assert!(found.is_empty(), "review each new site: {found:#?}");
    }
}
