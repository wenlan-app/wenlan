// SPDX-License-Identifier: Apache-2.0
//! What another chat, another AI tool or Wenlan itself changed since the
//! person last saw a card: one line under this chat's own changes (UX-ASK-6),
//! and beside it the skills and rules, with their words (UX-ASK-5).

use wenlan_types::personal_rules::{AiToolUndoRequest, PersonalRuleLayer};
use wenlan_types::receipt::{skill_saved, EarlierChanges, OpenItem, UpdatedItem, UpdatedKind};
use wenlan_types::rulesync::{AppliedChangeFrom, LeftOutReason, ToolChangeSentLine};
use wenlan_types::undo::{undo_code, UndoStep};
use wenlan_types::untold::{
    Told, ToldRequest, UntoldChanges, UntoldPage, UntoldRule, UntoldRuleKind, UntoldSkill,
};

use super::change_card::CARD_READ_DEADLINE;
use super::WenlanMcpServer;
use crate::plan_answer::AI_TOOL_MARKER;

/// Skills and rules shown with their words; more of them are counted on the
/// line, where Show has the words.
const APART: usize = 2;

/// `Codex`, `Codex and Cursor`, `Codex, Cursor and Gemini CLI`.
fn joined(names: &[&str]) -> String {
    match names {
        [rest @ .., last] if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// Where the skill's text is now, as the Skills page says it.
fn where_now(line: &ToolChangeSentLine) -> String {
    let tools: Vec<_> = line.tools.iter().map(String::as_str).collect();
    let own: Vec<_> = line
        .left_out
        .iter()
        .flatten()
        .filter(|left| left.why == LeftOutReason::OwnVersion)
        .map(|left| left.tool.as_str())
        .collect();
    let mut said = if line.added {
        match tools.is_empty() {
            true => String::new(),
            false => format!("Now in {}.", joined(&tools)),
        }
    } else if line.earlier {
        format!("An earlier change to it is still in {}.", joined(&tools))
    } else if !own.is_empty() {
        format!(
            "Now the same everywhere else you have it. {} {}.",
            joined(&own),
            match own.len() {
                1 => "keeps its own version",
                _ => "keep their own versions",
            }
        )
    } else if line.left_out.as_ref().is_some_and(Vec::is_empty) {
        "Now the same in all your tools.".into()
    } else {
        "Now the same in every tool that has it.".into()
    };
    if !line.other_files.is_empty() {
        said = format!("{said} Also changed: {}.", line.other_files.join(", "));
    }
    said.trim_start().to_owned()
}

/// What else there is to say of a rule change: where it came from or went.
fn rule_note(rule: &UntoldRule) -> Option<String> {
    let names = |tools: &[String]| joined(&tools.iter().map(String::as_str).collect::<Vec<_>>());
    match rule.kind {
        UntoldRuleKind::Added => Some(match rule.from {
            AppliedChangeFrom::Pages => "From what you wrote on your pages.".into(),
            from => format!("{}.", from.weekly_line()?),
        }),
        UntoldRuleKind::TakenOut => {
            Some("Not your own words, so it does not go to your tools.".into())
        }
        UntoldRuleKind::Changed => rule.by.as_deref().map(|by| made_by("Changed", by)),
        UntoldRuleKind::Shared => {
            // Said as it was then: the tools' files are not read again here.
            let mut said = Vec::new();
            if let Some(tool) = &rule.by {
                said.push(format!("Added in {tool}."));
            }
            if !rule.tools.is_empty() {
                said.push(format!("Wenlan shared it with {}.", names(&rule.tools)));
            }
            if !rule.waiting.is_empty() {
                let whose = names(&rule.waiting);
                said.push(format!(
                    "Not with {whose}: an edit there waited for your review."
                ));
            }
            Some(said.join(" ")).filter(|said| !said.is_empty())
        }
    }
}

/// "Changed by Codex.", by the name the person knows the AI tool by.
fn made_by(what: &str, by: &str) -> String {
    let name = wenlan_types::saved_from::ai_tool_name(by).unwrap_or(by);
    format!("{what} by {name}.")
}

/// Which AI tool saved a skill, or in which tool's own file it was changed;
/// nothing when it came from another computer.
fn skill_from(line: &ToolChangeSentLine, by: Option<&str>) -> Option<String> {
    let what = if line.added { "Added" } else { "Changed" };
    match by {
        Some(by) if !by.is_empty() => Some(made_by(what, by)),
        _ if line.tool.is_empty() => None,
        _ => Some(format!("{what} in {}.", line.tool)),
    }
}

/// The changes `item` is the card for, as the daemon names them.
fn codes(item: &UpdatedItem) -> Vec<String> {
    let taken_back = match &item.undo {
        Some(UndoStep::PageText {
            id,
            version,
            back_to,
            ..
        }) => Some((id, back_to + 1..=*version)),
        Some(UndoStep::AddedPage { id, version }) => Some((id, 1..=*version)),
        Some(UndoStep::ArchivedPage { id, version }) => Some((id, *version..=*version)),
        _ => None,
    };
    taken_back
        .into_iter()
        .flat_map(|(id, versions)| versions.map(move |version| (id, version)))
        .chain(item.wrote.iter().map(|(id, version)| (id, *version)))
        .map(|(id, version)| undo_code("page", id, version))
        .chain(item.saved_as.iter().cloned())
        .chain(match &item.undo {
            Some(UndoStep::Rules(AiToolUndoRequest::RuleChange { code })) => Some(code.clone()),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect()
}

impl WenlanMcpServer {
    /// Tell the daemon what this card shows, and get what no card showed yet.
    /// A daemon that is slow, or older than this, leaves the line out: it is
    /// told next time. What is not only counted comes second.
    pub(super) async fn earlier_changes(
        &self,
        own: &[UpdatedItem],
    ) -> (Option<EarlierChanges>, Vec<UpdatedItem>) {
        let untold = tokio::time::timeout(CARD_READ_DEADLINE, self.untold(own)).await;
        let Ok(Some(untold)) = untold else {
            return (None, Vec::new());
        };
        let shown = ToldRequest {
            until: untold.until,
            codes: untold
                .pages
                .iter()
                .flat_map(|page| page.codes.clone())
                .chain(untold.skills.iter().flat_map(|skill| skill.codes.clone()))
                .chain(untold.rules.iter().map(|rule| rule.code.clone()))
                .collect(),
        };
        // Without a clear answer the line stays on the card: told twice is
        // better than never.
        let _ = tokio::time::timeout(CARD_READ_DEADLINE, self.tell(shown)).await;
        let own: Vec<_> = own.iter().flat_map(|item| &item.saved_as).collect();
        let skills = untold.skills.into_iter().map(|skill| {
            let at = i64::try_from(skill.line.at).unwrap_or(i64::MAX);
            let own = own.contains(&&skill.undo.code);
            (at, self.earlier_skill(skill, own))
        });
        let rules = untold.rules.into_iter();
        let mut words: Vec<_> = skills
            .chain(rules.map(|rule| (rule.at, self.earlier_rule(rule))))
            .collect();
        words.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
        let mut words = words.into_iter().map(|(_, item)| item);
        let mut apart: Vec<_> = words.by_ref().take(APART).collect();
        for item in &mut apart {
            let what = match item.action.as_deref() {
                Some("created") => "added",
                Some("removed") => "removed",
                _ => "updated",
            };
            let several = item.text.as_ref().is_some_and(|text| text.count > 1);
            let kind = match (item.kind, several) {
                (UpdatedKind::Rule, true) => "Rules",
                (kind, _) => kind.label(),
            };
            item.said = Some(format!("{kind} {what} meanwhile"));
        }
        let items = untold
            .pages
            .into_iter()
            .map(|page| self.earlier_page(page))
            .chain(words);
        (EarlierChanges::new(items.collect(), untold.more), apart)
    }

    /// `own` when this chat's save joined what another chat did, so one Undo
    /// would take back both and this line offers none.
    fn earlier_skill(&self, skill: UntoldSkill, own: bool) -> UpdatedItem {
        let UntoldSkill {
            undo,
            by,
            not_shown,
            line,
            ..
        } = skill;
        let action = if line.added { "created" } else { "updated" };
        let mut note = skill_from(&line, by.as_deref()).unwrap_or_default();
        let from = by.unwrap_or_else(|| line.tool.clone());
        let opener = self.client.opener();
        let mut item = skill_saved(line.name.clone(), Some(action), false, from, &opener);
        note = format!("{note} {}", where_now(&line));
        match not_shown {
            0 => {}
            1 => note.push_str(" It changed once more before this."),
            more => note.push_str(&format!(" It changed {more} more times before this.")),
        }
        if own {
            note.push_str(" With this chat's own change in it, so there is no Undo here.");
        }
        item.note = Some(note.trim().to_owned()).filter(|note| !note.is_empty());
        item.text = line.changes;
        // The words cover every save this takes back.
        item.undo = (!own).then(|| UndoStep::Skill {
            code: undo.code,
            saves: undo.saves,
            shown: undo.saves,
            stays_in: Some(line.tool).filter(|tool| !tool.is_empty()),
        });
        item
    }

    fn earlier_rule(&self, rule: UntoldRule) -> UpdatedItem {
        let note = rule_note(&rule);
        let title = match rule.layers.as_slice() {
            [layer] => crate::updated::personal_rule_layer_title(layer),
            _ => "Your rules".into(),
        };
        let from = rule.by.unwrap_or_else(|| "Wenlan".into());
        let mut item = UpdatedItem::new(UpdatedKind::Rule, title, from);
        let action = match rule.kind {
            UntoldRuleKind::Added | UntoldRuleKind::Shared => "created",
            UntoldRuleKind::TakenOut => "removed",
            UntoldRuleKind::Changed => "updated",
        };
        item.action = Some(action.into());
        let open = match rule.layers.as_slice() {
            [PersonalRuleLayer::Tool { tool }] => Some(format!("tool-{tool}")),
            [PersonalRuleLayer::ReadWhenNeeded { name }] => Some(format!("read-{name}")),
            _ => None,
        };
        if let Some(open) = open {
            (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Rule(&open));
        }
        item.note = note;
        item.text = Some(rule.text);
        item.undo = (!rule.moved_on)
            .then_some(AiToolUndoRequest::RuleChange { code: rule.code })
            .map(UndoStep::Rules);
        item
    }

    pub(super) async fn tell(&self, shown: ToldRequest) -> Option<Told> {
        let (name, value) = AI_TOOL_MARKER;
        self.client
            .post_with_header("/api/changes/told", &shown, name, value)
            .await
            .ok()
    }

    async fn untold(&self, own: &[UpdatedItem]) -> Option<UntoldChanges> {
        let codes: Vec<_> = own.iter().flat_map(codes).collect();
        if !codes.is_empty() {
            self.tell(ToldRequest { until: None, codes }).await?;
        }
        let (name, value) = AI_TOOL_MARKER;
        self.client
            .get_with_header("/api/changes/untold", name, value)
            .await
            .ok()
    }

    fn earlier_page(&self, page: UntoldPage) -> UpdatedItem {
        let from = page.by.unwrap_or_else(|| "Wenlan".into());
        let mut item = UpdatedItem::new(UpdatedKind::Page, page.title, from);
        if page.archived {
            item.action = Some("archived".into());
            item.undo = Some(UndoStep::ArchivedPage {
                id: page.id,
                version: page.version,
            });
            return item;
        }
        item.action = Some(if page.added { "created" } else { "updated" }.into());
        (item.open_url, item.open_line) = self.client.open_parts(&OpenItem::Page(&page.id));
        item.text = page.text;
        item.undo = page.back_to.map(|back_to| match page.added {
            true => UndoStep::AddedPage {
                id: page.id,
                version: page.version,
            },
            false => UndoStep::PageText {
                id: page.id,
                version: page.version,
                back_to,
                persons: page.persons,
            },
        });
        item
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two chats saved one skill before a card showed it.
    #[test]
    fn ux_ask_5_a_skill_this_chat_changed_too_has_no_undo_meanwhile() {
        let server = crate::updated_tool_tests::server("http://127.0.0.1:1".into());
        let skill = || {
            serde_json::from_value(serde_json::json!({"undo": {"code": "aaaaaa", "saves": 2},
                "codes": ["bbbbbb", "aaaaaa"],
                "line": {"id": "s", "name": "eli5", "tool": "Codex", "tools": [], "at": 1}}))
            .unwrap()
        };
        assert!(server.earlier_skill(skill(), false).undo.is_some());
        let both = server.earlier_skill(skill(), true);
        assert!(both.undo.is_none());
        assert!(both.note.unwrap().ends_with("there is no Undo here."));
    }

    #[test]
    fn ux_ask_5_a_skill_says_which_tool_changed_it() {
        let from = |line: serde_json::Value, by: Option<&str>| {
            let mut whole = serde_json::json!({"id": "s", "name": "eli5", "tool": "", "tools": ["Cursor"], "at": 1});
            whole
                .as_object_mut()
                .unwrap()
                .extend(line.as_object().unwrap().clone());
            skill_from(&serde_json::from_value(whole).unwrap(), by)
        };
        let none = serde_json::json!({});
        for (line, by, want) in [
            (none.clone(), Some("codex"), Some("Changed by Codex.")),
            (
                serde_json::json!({"added": true}),
                Some("claude-code"),
                Some("Added by Claude Code."),
            ),
            // A tool Wenlan does not know keeps the name it gives itself.
            (none.clone(), Some("my-tool"), Some("Changed by my-tool.")),
            // Changed in the tool's own file, so nobody says who typed it.
            (
                serde_json::json!({"tool": "Codex"}),
                None,
                Some("Changed in Codex."),
            ),
            // Came along from another computer: nobody is named.
            (none, None, None),
        ] {
            assert_eq!(from(line, by).as_deref(), want);
        }
    }

    #[test]
    fn ux_ask_5_a_skill_says_where_its_text_is_now() {
        let said = |line: serde_json::Value| {
            let mut whole = serde_json::json!({"id": "s", "name": "eli5", "tool": "Claude Code", "tools": ["Codex", "Cursor"], "at": 1});
            whole
                .as_object_mut()
                .unwrap()
                .extend(line.as_object().unwrap().clone());
            where_now(&serde_json::from_value(whole).unwrap())
        };
        let own = |tools: &[&str]| -> Vec<_> {
            tools
                .iter()
                .map(|tool| serde_json::json!({"tool": tool, "why": "own_version"}))
                .collect()
        };
        for (line, want) in [
            (serde_json::json!({"left_out": []}), "Now the same in all your tools."),
            // Not known is not "all".
            (serde_json::json!({}), "Now the same in every tool that has it."),
            (
                serde_json::json!({"left_out": own(&["Gemini CLI"])}),
                "Now the same everywhere else you have it. Gemini CLI keeps its own version.",
            ),
            (
                serde_json::json!({"left_out": own(&["Gemini CLI", "OpenCode"])}),
                "Now the same everywhere else you have it. Gemini CLI and OpenCode keep their own versions.",
            ),
            (serde_json::json!({"earlier": true}), "An earlier change to it is still in Codex and Cursor."),
            (serde_json::json!({"added": true}), "Now in Codex and Cursor."),
            (
                serde_json::json!({"left_out": [], "other_files": ["a.md", "b.md"]}),
                "Now the same in all your tools. Also changed: a.md, b.md.",
            ),
        ] {
            assert_eq!(said(line), want);
        }
    }

    #[test]
    fn ux_ask_9_every_page_version_of_this_chat_is_named_once() {
        let mut item = UpdatedItem::new(UpdatedKind::Page, "Plan", "codex");
        item.undo = Some(UndoStep::PageText {
            id: "p".into(),
            version: 5,
            back_to: 3,
            persons: false,
        });
        // The same write, and one before somebody else's.
        item.wrote = vec![("p".into(), 2), ("p".into(), 5)];
        let mut named = [2, 4, 5].map(|version| undo_code("page", "p", version));
        named.sort();
        assert_eq!(codes(&item), named);

        // A deleted folder names the pages it archived.
        let mut folder = UpdatedItem::new(UpdatedKind::Folder, "Work", "codex");
        folder.wrote = vec![("q".into(), 7)];
        assert_eq!(codes(&folder), [undo_code("page", "q", 7)]);
    }
}
