// SPDX-License-Identifier: Apache-2.0
//! `read_skill`: an AI tool lists the skills the person holds and reads the
//! one a task needs. Read-only. Over the web it is the owner's alone, like
//! `read_personal_rules`.

use super::{query_success, WenlanMcpServer};
use crate::client::WenlanError;
use rmcp::{model::CallToolResult, ErrorData as McpError};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use wenlan_types::held_skills::{
    HeldSkillFileEntry, HeldSkillRead, HeldSkillReadRequest, HeldSkillScope, HeldSkillStore,
    HeldSkillSummary, HeldSkillsList,
};

pub(super) const HELD_SKILLS_PATH: &str = "/api/rules/personal/skills";
pub(super) const BUILTIN_SKILL_NAME: &str = "wenlan-sync";
const BUILTIN_SKILL_TEXT: &str = include_str!("../skills/wenlan-sync/SKILL.md");
const SKILL_FILE: &str = "SKILL.md";
const FILE_UNKNOWN: &str =
    "No such file in that skill. Call read_skill with the skill's name to see its files.";

pub(super) fn builtin_skill() -> HeldSkillSummary {
    let description = BUILTIN_SKILL_TEXT
        .strip_prefix("---\n")
        .and_then(|text| text.split_once("\n---"))
        .and_then(|(front_matter, _)| {
            front_matter
                .lines()
                .find_map(|line| line.strip_prefix("description: ").map(str::to_owned))
        });
    let mut hash = Sha256::new();
    hash.update(format!("{SKILL_FILE}\0{}\0", BUILTIN_SKILL_TEXT.len()).as_bytes());
    hash.update(BUILTIN_SKILL_TEXT.as_bytes());
    HeldSkillSummary {
        name: BUILTIN_SKILL_NAME.into(),
        description,
        store: HeldSkillStore::Builtin,
        scope: HeldSkillScope::Every,
        files: vec![HeldSkillFileEntry {
            path: SKILL_FILE.into(),
            readable: true,
        }],
        version: format!("{:x}", hash.finalize())[..16].to_owned(),
        last_suggestion: None,
        delivered: None,
        // This web-only helper is not delivered to the person's AI tools.
        // Keep the daemon's personal shared count unchanged when it is added.
        shared: false,
        reason: None,
        only_tool_id: None,
        only_tool: None,
        old_copy: false,
        withheld: false,
        left_out: Vec::new(),
        set_by: Some(wenlan_types::held_skills::SkillSetBy::Wenlan),
    }
}

#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadSkillParams {
    /// The skill's name, exactly as the list shows it. Leave out to list
    /// every skill the person holds.
    #[serde(default)]
    pub name: Option<String>,
    /// One file in that skill, by the path the list shows (for example
    /// `reference.md`). Leave out to read the skill's SKILL.md.
    #[serde(default)]
    pub file: Option<String>,
}

/// The daemon's reason code for a refusal, without any words after it.
fn reason_code(error: &WenlanError) -> &str {
    match error {
        WenlanError::Api {
            reason: Some(reason),
            ..
        } => reason
            .split_once(':')
            .map_or(reason.as_str(), |(code, _)| code),
        _ => "",
    }
}

/// What the AI tool is told when the daemon refuses. Daemon text is never
/// relayed: only these fixed sentences, chosen by the daemon's reason code.
fn refusal_text(error: WenlanError) -> &'static str {
    // A daemon that knows the route always names what is missing.
    if matches!(
        error,
        WenlanError::Api {
            status: 404,
            reason: None
        }
    ) {
        return "The Wenlan that is running does not know skills yet, so it may be an older version. The person can run `wenlan restart`, then try again.";
    }
    let code = reason_code(&error);
    match code {
        "held_skill_unknown" => "No such skill. Call read_skill with no name to list the skills.",
        "held_skill_file_unknown" => FILE_UNKNOWN,
        "held_skill_withheld" => {
            "That skill's text is not returned: Wenlan does not update it in the person's tools (its safety check did not pass, or its stored files could not be read whole); its line in list_skills says why. The person can remove it by running `wenlan skills remove` with its name in their own terminal, or install it again once its check passes."
        }
        "held_skill_file_unreadable" => {
            "That file is not returned: only text files of at most 64 KiB that cannot run are read."
        }
        _ => "Wenlan could not read the held skills. No skill text was returned.",
    }
}

/// A skill's own SKILL.md that cannot be shown, most often because it grew
/// past the size limit. The reply says why and how the person gets past it.
/// A version read before is kept, so a save from here is still checked.
const SKILL_TEXT_UNREADABLE: &str = "That skill's text is not returned: its SKILL.md cannot be shown here, most often because it is over 64 KiB. Don't save an edit to a text you have not read. The person can shorten the file, then call read_skill again.";

/// A shared skill the person removed from some tools by hand: its reason
/// says how the person puts it back, in their own terminal. Which tools is
/// for the app's Skills page; the reason names them.
fn put_back_step(skill: &mut HeldSkillSummary) {
    if skill.left_out.is_empty() {
        return;
    }
    skill.left_out.clear();
    let step = format!(
        "To put it back, the person runs `wenlan skills share {}` in their own terminal.",
        skill.name
    );
    skill.reason = Some(match skill.reason.take() {
        Some(reason) => format!("{reason} {step}"),
        None => step,
    });
}

fn share_receipt_notice(receipt: &wenlan_types::held_skills::HeldSkillsAutoShare) -> String {
    if receipt.complete {
        format!(
            "Now in every tool: {}. To undo, the person runs `wenlan skills undo-share {}` in their own terminal.",
            receipt.name, receipt.name
        )
    } else {
        format!(
            "Only reached some tools: {}. {}Run `wenlan skills list --json` to see which tools have it. To undo, the person runs `wenlan skills undo-share {}` in their own terminal.",
            receipt.name,
            receipt
                .reason
                .as_deref()
                .map(|reason| format!("{reason} "))
                .unwrap_or_default(),
            receipt.name
        )
    }
}

/// Wenlan answered that this skill does not exist any more, so it can be
/// made again on no older text. Any other refusal (its text too long to
/// show, withheld, a request Wenlan cannot take) says nothing about the
/// version last read, so that version stays and the next save is still
/// checked against it. An empty name, or one with a line break, is a rules
/// text among the last reads, never a skill, so no answer about it clears
/// anything here.
fn skill_gone(name: &str, error: &WenlanError) -> bool {
    !name.is_empty() && !name.contains('\n') && reason_code(error) == "held_skill_unknown"
}

impl WenlanMcpServer {
    pub async fn read_skill_impl(
        &self,
        params: ReadSkillParams,
    ) -> Result<CallToolResult, McpError> {
        // The person's skills belong to no Space: over the web only the
        // owner's whole-library connection reads them.
        let web = self.transport == super::TransportMode::Http;
        if web && !self.owner_web_reads_personal_rules() {
            return Err(McpError::invalid_params(
                "Skills are available only through local stdio MCP.",
                None,
            ));
        }
        let Some(name) = params.name else {
            if params.file.is_some() {
                return Err(McpError::invalid_params(
                    "Name the skill to read one of its files.",
                    None,
                ));
            }
            return match self.client.get::<HeldSkillsList>(HELD_SKILLS_PATH).await {
                Ok(mut list) => {
                    // Where each skill sits on disk is for the app's Skills
                    // page; an AI tool reads the skills, not the folders.
                    list.tools.clear();
                    for skill in &mut list.skills {
                        skill.delivered = None;
                        put_back_step(skill);
                    }
                    if web
                        && !list
                            .skills
                            .iter()
                            .any(|skill| skill.name == BUILTIN_SKILL_NAME)
                    {
                        list.skills.push(builtin_skill());
                    }
                    let notices = list
                        .auto_shared
                        .iter()
                        .map(share_receipt_notice)
                        .collect::<Vec<_>>();
                    let mut result = query_success(list)?;
                    for notice in notices {
                        result.content.push(rmcp::model::ContentBlock::text(notice));
                    }
                    Ok(result)
                }
                Err(error) => Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(refusal_text(error)),
                ])),
            };
        };
        if web && name == BUILTIN_SKILL_NAME {
            if params
                .file
                .as_deref()
                .is_some_and(|file| file != SKILL_FILE)
            {
                return Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(FILE_UNKNOWN),
                ]));
            }
            let skill = builtin_skill();
            return query_success(HeldSkillRead {
                name: skill.name,
                description: skill.description,
                store: skill.store,
                scope: skill.scope,
                file: SKILL_FILE.into(),
                text: BUILTIN_SKILL_TEXT.into(),
                files: skill.files,
                version: skill.version,
                last_suggestion: skill.last_suggestion,
                set_aside: None,
            });
        }
        let request = HeldSkillReadRequest {
            name,
            file: params.file,
        };
        match self
            .client
            .post::<_, HeldSkillRead>("/api/rules/personal/skills/read", &request)
            .await
        {
            Ok(read) => {
                // Only SKILL.md shows the text a save sends back: reading a
                // file beside it does not make an older SKILL.md current.
                if !web && read.file == "SKILL.md" {
                    self.last_reads
                        .saw(&request.name, &read.version, &read.text);
                }
                query_success(read)
            }
            Err(error) => {
                if !web && request.file.is_none() && skill_gone(&request.name, &error) {
                    self.last_reads.not_shown(&request.name);
                }
                let own_text = request
                    .file
                    .as_deref()
                    .is_none_or(|file| file == "SKILL.md");
                let text = if own_text && reason_code(&error) == "held_skill_file_unreadable" {
                    SKILL_TEXT_UNREADABLE
                } else {
                    refusal_text(error)
                };
                Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(text),
                ]))
            }
        }
    }

    /// Where a save goes, with the version the edit was made on. `Err` says
    /// why Wenlan can't tell which one that is.
    pub(super) fn save_skill_path(
        &self,
        name: &str,
        base_version: Option<&str>,
    ) -> Result<String, &'static str> {
        let read = self.last_reads.base(name, base_version)?;
        Ok(match read.filter(|read| !read.version.is_empty()) {
            Some(read) => format!("/api/skills/registry/save?read_version={}", read.version),
            None => "/api/skills/registry/save".to_owned(),
        })
    }

    /// After its own save the AI tool knows the text it sent.
    pub(super) async fn knows_saved_skill(&self, name: &str) {
        let request = HeldSkillReadRequest {
            name: name.to_owned(),
            file: None,
        };
        let read = self
            .client
            .post::<_, HeldSkillRead>("/api/rules/personal/skills/read", &request)
            .await;
        match read {
            Ok(read) => self.last_reads.saw(name, &read.version, &read.text),
            Err(error) if skill_gone(name, &error) => self.last_reads.not_shown(name),
            // Unread, the save stays on the version known before it, which the
            // daemon refuses rather than dropping lines.
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ux_skill_42_partial_share_notice_names_status_and_undo_next_steps() {
        let notice = share_receipt_notice(&wenlan_types::held_skills::HeldSkillsAutoShare {
            name: "example".into(),
            tools: vec!["Claude Code".into()],
            only_tool_id: "claudecode".into(),
            only_tool: "Claude Code".into(),
            complete: false,
            reason: Some("Codex could not be reached.".into()),
        });
        assert!(notice.contains("Only reached some tools: example."));
        assert!(notice.contains("Codex could not be reached. Run `wenlan skills list --json`"));
        assert!(notice.contains("wenlan skills undo-share example"));
        assert!(!notice.contains("Undo in Wenlan"), "{notice}");
        let complete = share_receipt_notice(&wenlan_types::held_skills::HeldSkillsAutoShare {
            name: "example".into(),
            tools: vec!["Claude Code".into(), "Codex".into()],
            only_tool_id: "claudecode".into(),
            only_tool: "Claude Code".into(),
            complete: true,
            reason: None,
        });
        assert_eq!(
            complete,
            "Now in every tool: example. To undo, the person runs `wenlan skills undo-share example` in their own terminal."
        );
    }

    #[test]
    fn ux_skill_46_a_skill_removed_from_one_tool_lists_how_to_put_it_back() {
        let mut skill = builtin_skill();
        skill.name = "cite".into();
        skill.reason = Some("Not in Codex because you removed it there.".into());
        skill.left_out = vec!["codexcli".into()];
        put_back_step(&mut skill);
        assert_eq!(
            skill.reason.as_deref(),
            Some("Not in Codex because you removed it there. To put it back, the person runs `wenlan skills share cite` in their own terminal.")
        );
        assert!(skill.left_out.is_empty());
        // Any other row is listed as the daemon gave it.
        let mut other = builtin_skill();
        let before = other.clone();
        put_back_step(&mut other);
        assert_eq!(other, before);
    }

    #[test]
    fn a_refusal_never_relays_daemon_text() {
        let leaked = WenlanError::Api {
            status: 422,
            reason: Some("held_skill_unknown: sk-live-SECRET".into()),
        };
        assert_eq!(
            refusal_text(leaked),
            "No such skill. Call read_skill with no name to list the skills."
        );
        let other = WenlanError::Api {
            status: 500,
            reason: Some("SKILL.md body text".into()),
        };
        assert!(!refusal_text(other).contains("body"));
        let unchecked = WenlanError::Api {
            status: 422,
            reason: Some("held_skill_withheld: anything".into()),
        };
        assert!(refusal_text(unchecked).contains("its line in list_skills says why"));
    }

    /// The daemon's refusal of a withheld skill reaches read_skill as its
    /// own next step, not as "could not read the held skills".
    #[test]
    fn ux_skill_12_a_withheld_skill_read_says_why_and_what_to_do() {
        let body = br#"{"error":"held_skill_withheld: That skill's text is not returned. Remove it, or install it again once its check passes."}"#;
        let refused = WenlanError::Api {
            status: 422,
            reason: crate::client::parse_api_error_reason(body),
        };
        let text = refusal_text(refused);
        assert!(text.contains("its safety check did not pass"), "{text}");
        assert!(text.contains("`wenlan skills remove`"), "{text}");
        assert!(!text.contains("could not read the held skills"), "{text}");
    }
}
