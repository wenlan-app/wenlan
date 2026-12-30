// SPDX-License-Identifier: Apache-2.0
//! What `wenlan setup` says at its end (UX-CLI-6 and UX-CLI-8): which AI tools
//! are connected and what each got from the others.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use wenlan_core::rulesync_personal::PERSONAL_TARGETS;
use wenlan_types::rulesync::SharingTool;

/// The rule lines and skills in one AI tool's own files.
#[derive(Default, Clone, PartialEq, Eq)]
struct Contents {
    rules: BTreeSet<String>,
    skills: BTreeSet<String>,
    /// The file has Wenlan's own section on looking up earlier facts.
    pointer: bool,
}

/// The same for every AI tool, by its name.
#[derive(Default)]
pub(super) struct ToolContents(BTreeMap<&'static str, Contents>);

impl ToolContents {
    pub(super) fn read(home: &Path) -> Self {
        let read = |target: &wenlan_core::rulesync_personal::PersonalTarget| {
            let file =
                std::fs::read_to_string(home.join(target.rules.destination)).unwrap_or_default();
            // The pointer Wenlan writes into every file is not the person's rule.
            let own = wenlan_core::skill_grow::without_memory_pointer(&file);
            Contents {
                pointer: file.contains(wenlan_core::skill_grow::MEMORY_POINTER_LINE),
                rules: own
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty() && !line.starts_with('#'))
                    .map(str::to_string)
                    .collect(),
                skills: target
                    .skill_roots()
                    .filter_map(|root| std::fs::read_dir(home.join(root)).ok())
                    .flat_map(|folder| folder.flatten())
                    .filter(|skill| skill.path().join("SKILL.md").is_file())
                    .filter_map(|skill| skill.file_name().into_string().ok())
                    .collect(),
            }
        };
        Self(
            PERSONAL_TARGETS
                .iter()
                .map(|target| (target.tool.display_name(), read(target)))
                .collect(),
        )
    }

    /// What Wenlan itself added to the tools' rule files, the person's own file
    /// included: never added without a word (UX-CLI-8).
    pub(super) fn pointer_line(&self, now: &Self) -> Option<&'static str> {
        now.0
            .iter()
            .any(|(tool, now)| now.pointer && !self.0.get(tool).is_some_and(|had| had.pointer))
            .then_some(
                "Your AI tools' rule files now also say to look up facts from earlier work in Wenlan.",
            )
    }

    /// Whether a tool now has a skill that only another tool had.
    pub(super) fn gained_skills(&self, now: &Self) -> bool {
        now.0.iter().any(|(tool, now)| {
            let had = self.0.get(tool);
            now.skills.iter().any(|skill| {
                !had.is_some_and(|had| had.skills.contains(skill))
                    && self.0.values().any(|other| other.skills.contains(skill))
            })
        })
    }

    /// One line for each tool that now has something another tool had, with
    /// what sharing added from `shared`.
    pub(super) fn received(&self, now: &Self, shared: &[SharingTool]) -> Vec<String> {
        let nothing = Contents::default();
        now.0
            .iter()
            .filter_map(|(tool, now)| {
                let before = self.0.get(tool).unwrap_or(&nothing);
                let new_rules: Vec<_> = now.rules.difference(&before.rules).collect();
                let others = || self.0.iter().filter(|(other, _)| *other != tool);
                let from: Vec<_> = others()
                    .filter(|(_, had)| new_rules.iter().any(|rule| had.rules.contains(*rule)))
                    .map(|(other, _)| *other)
                    .collect();
                let rules = new_rules
                    .iter()
                    .filter(|rule| others().any(|(_, had)| had.rules.contains(**rule)))
                    .count();
                let skills: Vec<_> = now
                    .skills
                    .difference(&before.skills)
                    .filter(|skill| others().any(|(_, had)| had.skills.contains(*skill)))
                    .map(String::as_str)
                    .collect();
                let shared = shared.iter().find(|shared| shared.tool == **tool);
                received_line(tool, rules, &from, &skills, shared)
            })
            .collect()
    }
}

/// "Codex follows your 2 Claude Code rules and has your release-notes skill."
fn received_line(
    tool: &str,
    rules: usize,
    from: &[&str],
    skills: &[&str],
    shared: Option<&SharingTool>,
) -> Option<String> {
    let mut has = Vec::new();
    match skills {
        [] => {}
        [one] => has.push(format!("your {one} skill")),
        many => has.push(format!("{} of your skills", many.len())),
    }
    if let Some(shared) = shared {
        for (word, names) in [
            ("command", &shared.commands),
            ("subagent", &shared.subagents),
            ("MCP server", &shared.mcp_servers),
            ("hook", &shared.hooks),
        ] {
            match names.len() {
                0 => {}
                1 => has.push(format!("1 of your {word}s")),
                many => has.push(format!("{many} of your {word}s")),
            }
        }
    }
    let mut parts = Vec::new();
    if rules > 0 {
        let from = match from {
            [one] => format!("{one} "),
            _ => String::new(),
        };
        let s = if rules == 1 { "" } else { "s" };
        parts.push(format!("follows your {rules} {from}rule{s}"));
    }
    if !has.is_empty() {
        parts.push(format!("has {}", listed(&has)));
    }
    (!parts.is_empty()).then(|| format!("{tool} {}.", parts.join(" and ")))
}

/// "a", "a and b", "a, b and c".
pub(super) fn listed<T: AsRef<str>>(items: &[T]) -> String {
    let names: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
    match names.as_slice() {
        [] => String::new(),
        [one] => one.to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(home: &Path, path: &str, text: &str) {
        let path = home.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    #[test]
    fn ux_cli_8_setup_says_what_each_tool_got_from_the_others() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        write(
            home,
            ".claude/CLAUDE.md",
            "# Mine\n\n- Be brief.\n- Run tests.\n",
        );
        write(home, ".claude/skills/release-notes/SKILL.md", "x");
        write(home, ".codex/AGENTS.md", "- Small commits.\n");
        let before = ToolContents::read(home);
        assert!(before.received(&before, &[]).is_empty());
        assert!(!before.gained_skills(&before));

        write(
            home,
            ".codex/AGENTS.md",
            "# Mine\n- Be brief.\n- Run tests.\n- Small commits.\n\nWritten by Wenlan.\n",
        );
        write(home, ".agents/skills/release-notes/SKILL.md", "x");
        let now = ToolContents::read(home);
        assert!(before.gained_skills(&now));
        assert_eq!(
            before.received(&now, &[]),
            ["Codex follows your 2 Claude Code rules and has your release-notes skill."]
        );
        let shared = SharingTool {
            tool: "Codex".into(),
            commands: vec!["a".into(), "b".into()],
            mcp_servers: vec!["docs".into()],
            ..Default::default()
        };
        assert_eq!(
            before.received(&now, &[shared]),
            ["Codex follows your 2 Claude Code rules and has your release-notes skill, 2 of your commands and 1 of your MCP servers."]
        );
    }

    /// Left by an earlier Wenlan in one tool, written again into the other.
    #[test]
    fn ux_cli_8_the_line_wenlan_writes_is_not_one_of_your_rules() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let pointer = wenlan_core::skill_grow::memory_pointer_section();
        write(home, ".claude/CLAUDE.md", &pointer);
        let before = ToolContents::read(home);
        write(home, ".codex/AGENTS.md", &pointer);
        let now = ToolContents::read(home);
        assert!(before.received(&now, &[]).is_empty());
        assert!(before.pointer_line(&now).is_some());
        assert_eq!(now.pointer_line(&now), None, "said once");

        write(
            home,
            ".claude/CLAUDE.md",
            &format!("- Be brief.\n\n{pointer}"),
        );
        let before = ToolContents::read(home);
        write(
            home,
            ".codex/AGENTS.md",
            &format!("- Be brief.\n\n{pointer}"),
        );
        assert_eq!(
            before.received(&ToolContents::read(home), &[]),
            ["Codex follows your 1 Claude Code rule."]
        );
    }
}
