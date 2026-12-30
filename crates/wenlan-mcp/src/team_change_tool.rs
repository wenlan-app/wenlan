// SPDX-License-Identifier: Apache-2.0
//! UX-TEAM-1. Only a host prompt can answer. No tool takes a yes, a
//! question id or the person's key from the model.

use super::{TransportMode, WenlanMcpServer};
use crate::client::WenlanError;
use crate::plan_answer::{plan_answer_source, AnswerSource, HostAnswer, AI_TOOL_MARKER};
use rmcp::{
    model::{CallToolResult, ContentBlock},
    service::{Peer, RoleServer},
};
use schemars::JsonSchema;
use serde::Deserialize;
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::team::{
    TeamAccess, TeamAnswer, TeamChange, TeamChangeReply, TeamQuestion, TeamSpaceAccess,
};

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AskToChangeTeamParams {
    action: Action,
    /// Name.
    person: String,
    /// Full list for invite or change_spaces. [] means whole team for invite,
    /// no Spaces for change_spaces. Omit for remove.
    spaces: Option<Vec<Grant>>,
}

#[derive(Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Action {
    Invite,
    ChangeSpaces,
    Remove,
}

#[derive(Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Grant {
    space: String,
    /// Read by default.
    #[serde(default)]
    access: Access,
}

#[derive(Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum Access {
    #[default]
    Read,
    Edit,
}

fn refusal(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

pub(super) fn people() -> CallToolResult {
    refusal("Use Wenlan's People screen or your own terminal.")
}

// No clipboard process is compiled into the test build, even without a fake.
#[cfg(test)]
thread_local! {
    static CLIPBOARD: std::cell::RefCell<Option<Vec<String>>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
async fn copy_link(link: &str) -> bool {
    CLIPBOARD.with_borrow_mut(|clipboard| {
        let Some(copies) = clipboard else {
            return false;
        };
        copies.push(link.to_owned());
        true
    })
}

#[cfg(not(test))]
async fn copy_link(link: &str) -> bool {
    use std::process::Stdio;
    use tokio::{io::AsyncWriteExt, process::Command};

    async fn write(mut command: Command, link: &str) -> std::io::Result<bool> {
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdin.take().ok_or(std::io::ErrorKind::BrokenPipe)?;
        input.write_all(link.as_bytes()).await?;
        drop(input);
        Ok(child.wait().await?.success())
    }

    #[cfg(target_os = "macos")]
    let copy = async {
        write(Command::new("/usr/bin/pbcopy"), link)
            .await
            .unwrap_or(false)
    };
    #[cfg(windows)]
    let copy = async {
        let Some(root) = std::env::var_os("SystemRoot").map(std::path::PathBuf::from) else {
            return false;
        };
        let path = root.join("System32").join("clip.exe");
        path.is_absolute() && write(Command::new(path), link).await.unwrap_or(false)
    };
    #[cfg(target_os = "linux")]
    let copy = async {
        if write(Command::new("wl-copy"), link).await.unwrap_or(false) {
            return true;
        }
        let mut command = Command::new("xclip");
        command.args(["-selection", "clipboard"]);
        write(command, link).await.unwrap_or(false)
    };
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    let copy = async { false };
    tokio::time::timeout(std::time::Duration::from_secs(3), copy)
        .await
        .unwrap_or(false)
}

fn relay(id: String, version: String, answer: Option<HostAnswer>) -> Option<TeamAnswer> {
    // Never pass call metadata. There's no card button for team changes.
    let AnswerSource::HostPrompt = plan_answer_source("ask_to_change_team", None, answer).ok()?
    else {
        return None;
    };
    Some(TeamAnswer {
        id,
        version,
        source: AiToolAnswerSource::HostPrompt,
    })
}

impl WenlanMcpServer {
    pub(super) fn can_ask_about_team(&self, peer: &Peer<RoleServer>) -> bool {
        self.transport == TransportMode::Stdio
            && self.agent_identity.team_member().is_none()
            && self.team_library.is_none()
            && self.space_pin.is_none()
            && !crate::lock_state::is_locked()
            && self.client.is_local()
            && self.host_prompt_reaches_the_person(peer)
    }

    pub(super) async fn ask_to_change_team_impl(
        &self,
        peer: &Peer<RoleServer>,
        params: AskToChangeTeamParams,
    ) -> CallToolResult {
        if !self.can_ask_about_team(peer) {
            return people();
        }
        let person = params.person;
        let spaces = params.spaces.map(|list| {
            list.into_iter()
                .map(|grant| TeamSpaceAccess {
                    space: grant.space,
                    access: match grant.access {
                        Access::Read => TeamAccess::Read,
                        Access::Edit => TeamAccess::Write,
                    },
                    id: None,
                })
                .collect()
        });
        let change = match (params.action, spaces) {
            (Action::Invite, Some(spaces)) => TeamChange::Invite { person, spaces },
            (Action::ChangeSpaces, Some(spaces)) => TeamChange::ChangeSpaces { person, spaces },
            (Action::Remove, None) => TeamChange::Remove { person },
            _ => return refusal("Give the full list of Spaces for an invite or access change. For removal, give only the name."),
        };
        let question = self
            .client
            .post_with_header::<_, TeamQuestion>(
                "/api/team/ai-tool/question",
                &change,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await;
        let (id, version, lines) = match question {
            Ok(TeamQuestion::Ask { id, version, lines }) => (id, version, lines),
            Ok(TeamQuestion::Refused(message)) => return refusal(&message),
            Err(_) => return people(),
        };
        let form = self.box_form(peer);
        let lines: Vec<_> = lines.iter().map(String::as_str).collect();
        let Some(message) = form.lay_out(&lines, "makes this change") else {
            return refusal("The full question won't fit here. Use Wenlan's People screen.");
        };
        let answer = form.ask(peer, message).await;
        let Some(answer) = relay(id, version, answer) else {
            return CallToolResult::success(vec![ContentBlock::text(
                "Nothing changed. Use Wenlan's People screen to try again.",
            )]);
        };
        match self
            .client
            .post_with_header::<_, TeamChangeReply>(
                "/api/team/ai-tool/answer",
                &answer,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
        {
            Ok(TeamChangeReply { message, link }) => {
                let reply = match link {
                    None => message,
                    Some(link) if copy_link(&link).await => format!(
                        "{message}. The invite link is on your clipboard. Send it to them privately."
                    ),
                    Some(_) => format!(
                        "{message}, but the link couldn't be copied. In Wenlan, choose New invite link under People."
                    ),
                };
                CallToolResult::success(vec![ContentBlock::text(reply)])
            }
            Err(WenlanError::Api { status: 409, .. }) => {
                refusal("The team changed or the question expired. Ask again.")
            }
            Err(_) => refusal("Wenlan couldn't confirm the change. Check Wenlan's People screen."),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::{AgentIdentity, WenlanClient};
    use crate::updated_tool_tests::{server, McpTestClient};
    use serde_json::json;
    use tracing_subscriber::prelude::*;
    use wiremock::{
        matchers::{body_json, header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    const TOOL: &str = "ask_to_change_team";
    const LINK: &str = "https://team.example.com/join#wlt_private";

    #[test]
    fn ux_team_1_five_spaces_and_lost_editing_fit_the_box() {
        use super::super::rule_answer_tool::BoxForm;
        use wenlan_core::{team, team_library::Library};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(team::TEAM_FILE);
        let owner = team::ensure_owner(&path, "Owner").unwrap();
        team::rename_team(&path, "Acme").unwrap();
        let library = Library::new(path.clone(), false);
        for name in ["Design", "Sales", "Ops", "HR", "Support"] {
            library.create_group(&owner.id, name, true).unwrap();
        }
        let space = |name: &str, access| TeamSpaceAccess {
            space: name.into(),
            access,
            id: None,
        };
        let read = TeamAccess::Read;
        let edit = TeamAccess::Write;
        let invite = TeamChange::Invite {
            person: "Amy".into(),
            spaces: vec![
                space("Design", read),
                space("Sales", read),
                space("HR", read),
                space("Ops", edit),
                space("Support", edit),
            ],
        };
        let plan =
            team::TeamChangePlan::prepare(&path, invite, Some("https://team.example.com".into()))
                .unwrap();
        let lines = plan.lines.iter().map(String::as_str).collect::<Vec<_>>();
        for form in [BoxForm::Choice, BoxForm::TwoButtons] {
            let question = form.lay_out(&lines, "makes this change").unwrap();
            assert!(question.contains("https://team.example.com"));
            assert!(question.contains("Copies link to clipboard."));
            assert!(question.contains("Anyone with it can join until you remove them."));
        }
        team::invite_with_key(&path, "Amy", &[space("Design", edit), space("HR", read)]).unwrap();
        let change = TeamChange::ChangeSpaces {
            person: "Amy".into(),
            spaces: vec![
                space("Design", read),
                space("Sales", read),
                space("Ops", edit),
                space("Support", edit),
            ],
        };
        let plan = team::TeamChangePlan::prepare(&path, change, None).unwrap();
        let lines = plan.lines.iter().map(String::as_str).collect::<Vec<_>>();
        for form in [BoxForm::Choice, BoxForm::TwoButtons] {
            let question = form.lay_out(&lines, "makes this change").unwrap();
            assert!(question.contains("Can read “Design”, “Sales”."));
            assert!(question.contains("Can edit “Ops”, “Support” after signing in."));
            assert!(question.contains("Loses “HR” (can read)."));
            assert!(question.contains("Loses editing in “Design”."));
        }
    }

    #[tokio::test]
    async fn ux_team_1_only_a_host_yes_copies_the_link_and_it_never_reaches_chat_or_logs() {
        let _lock = crate::lock_state::ENV_LOCK.lock().await;
        let log = tempfile::NamedTempFile::new().unwrap();
        let subscriber = tracing_subscriber::registry()
            .with(tracing_subscriber::fmt::layer().with_writer(log.reopen().unwrap()));
        let _guard = tracing::subscriber::set_default(subscriber);
        let daemon = MockServer::start().await;
        let lines = [
            "Invite “Amy” to “Acme”?",
            "Link for https://team.example.com.",
            "Can read “Design”.",
            "Copies link to clipboard. Anyone with it can join until you remove them.",
        ];
        Mock::given(method("POST")).and(path("/api/team/ai-tool/question"))
            .and(header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
            .and(body_json(json!({"action":"invite","person":"Amy","spaces":[{"space":"Design","access":"read"}]})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"ask":{"id":"id","version":"v","lines":lines}})))
            .expect(6).mount(&daemon).await;
        Mock::given(method("POST"))
            .and(path("/api/team/ai-tool/answer"))
            .and(header(AI_TOOL_MARKER.0, AI_TOOL_MARKER.1))
            .and(body_json(
                json!({"id":"id","version":"v","source":"host_prompt"}),
            ))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(json!({"message":"Invited Amy to Acme","link":LINK})),
            )
            .expect(2)
            .mount(&daemon)
            .await;
        let (mut client, _, task) = McpTestClient::connect_with(
            server(daemon.uri()),
            json!({"name":"codex-mcp-client","version":"1.0"}),
            json!({"elicitation":{"form":{}}}),
        )
        .await;
        let args = json!({"action":"invite","person":"Amy","spaces":[{"space":"Design"}]});
        let missing = "No usable invite address is set. Restart the team in your own terminal with wenlan team start \"<current team name>\" --as \"<your name>\" --url \"<address members use>\" --port <current port>";
        Mock::given(method("POST"))
            .and(path("/api/team/ai-tool/question"))
            .and(body_json(
                json!({"action":"invite","person":"Bo","spaces":[]}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"refused":missing})))
            .expect(1)
            .mount(&daemon)
            .await;
        let refused = client
            .call_tool(TOOL, json!({"action":"invite","person":"Bo","spaces":[]}))
            .await;
        assert_eq!(refused["result"]["content"][0]["text"], missing);
        Mock::given(method("POST"))
            .and(path("/api/team/ai-tool/question"))
            .and(body_json(json!({"action":"remove","person":"Amy"})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "ask":{"id":"long","version":"v","lines":["Remove Amy from Acme?", "Design".repeat(60)]}
            })))
            .expect(1)
            .mount(&daemon)
            .await;
        let too_long = client
            .request_answering(
                "tools/call",
                json!({"name":TOOL,"arguments":{"action":"remove","person":"Amy"}}),
                |_| panic!("the question would be cut"),
            )
            .await;
        assert!(too_long.to_string().contains("People screen"));
        let forged = client
            .call_tool(TOOL, json!({"action":"remove","person":"Amy","yes":true}))
            .await;
        assert!(forged["error"].is_object() || forged["result"]["isError"] == true);
        let mut asked = false;
        CLIPBOARD.set(Some(Vec::new()));
        super::super::rule_answer_tool::NEXT_PROMPT_TIMEOUT
            .set(Some(std::time::Duration::from_millis(100)));
        let timeout = client
            .request_answering(
                "tools/call",
                json!({"name":TOOL,"arguments":args}),
                |prompt| {
                    asked |= prompt["method"] == "elicitation/create";
                    None
                },
            )
            .await;
        assert!(asked && timeout.to_string().contains("Nothing changed"));
        for answer in [
            json!({"action":"decline"}),
            json!({"action":"cancel"}),
            json!({"action":"accept","content":{"answer":"Not now"}}),
            json!({"action":"accept","content":{"answer":"Yes"}}),
        ] {
            let reply = client
                .request_answering(
                    "tools/call",
                    json!({"name":TOOL,"arguments":args,"_meta":{"openai/action_name":TOOL}}),
                    |prompt| {
                        assert_eq!(prompt["method"], "elicitation/create");
                        assert_eq!(
                            prompt["params"]["message"],
                            format!("{} Only you can answer this.", lines.join(" "))
                        );
                        assert_eq!(
                            prompt["params"]["requestedSchema"]["properties"]["answer"]["default"],
                            "Not now"
                        );
                        Some(answer.clone())
                    },
                )
                .await;
            assert!(!reply.to_string().contains(LINK));
            if answer["content"]["answer"] == "Yes" {
                assert_eq!(reply["result"]["content"][0]["text"],
                    "Invited Amy to Acme. The invite link is on your clipboard. Send it to them privately.");
            }
        }
        assert_eq!(CLIPBOARD.take().unwrap(), [LINK]);
        let failed = client
            .request_answering("tools/call", json!({"name":TOOL,"arguments":args}), |_| {
                Some(json!({"action":"accept","content":{"answer":"Yes"}}))
            })
            .await;
        assert!(!failed.to_string().contains(LINK));
        assert_eq!(failed["result"]["content"][0]["text"],
            "Invited Amy to Acme, but the link couldn't be copied. In Wenlan, choose New invite link under People.");
        drop(client);
        task.await.unwrap();
        daemon.verify().await;
        let logged = std::fs::read_to_string(log.path()).unwrap();
        assert!(logged.contains("Service initialized"));
        assert!(!logged.contains(LINK));
    }

    #[tokio::test]
    async fn ux_team_1_no_box_member_and_web_connections_never_offer_or_call_the_tool() {
        let _lock = crate::lock_state::ENV_LOCK.lock().await;
        let uri = "http://127.0.0.1:9";
        let host = json!({"name":"claude-code","version":"1.0"});
        for (transport, identity, capabilities) in [
            (
                TransportMode::Stdio,
                AgentIdentity::from("agent".to_string()),
                json!({}),
            ),
            (
                TransportMode::Stdio,
                AgentIdentity::from("agent".to_string()).for_team_member("member".into()),
                json!({"elicitation":{}}),
            ),
            (
                TransportMode::Http,
                AgentIdentity::from("agent".to_string()),
                json!({"elicitation":{}}),
            ),
        ] {
            let server = WenlanMcpServer::new_with_identity(
                WenlanClient::new(uri.into()),
                transport,
                identity,
                None,
            );
            let (mut client, _, _task) =
                McpTestClient::connect_with(server, host.clone(), capabilities).await;
            assert!(!client
                .request("tools/list", json!({}))
                .await
                .to_string()
                .contains(TOOL));
            let reply = client
                .call_tool(TOOL, json!({"action":"remove","person":"Amy"}))
                .await;
            assert!(reply.to_string().contains("People screen"));
        }
    }
}
