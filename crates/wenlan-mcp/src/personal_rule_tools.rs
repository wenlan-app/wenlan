// SPDX-License-Identifier: Apache-2.0
//! Read and propose edits to the one personal-rules store. Applying a plan is
//! deliberately left to the person in the terminal.

use super::{
    last_reads::{rule_name, ONE_AT_A_TIME, SHARED_RULES, WAITING_RULES},
    query_success, WenlanMcpServer,
};
use crate::client::WenlanError;
use rmcp::{
    model::{CallToolResult, Extensions},
    ErrorData as McpError,
};
use serde::{Deserialize, Serialize};
use wenlan_types::personal_rules::{
    PersonalRuleEdit, PersonalRuleLayer, PersonalRulePlan, PersonalRuleProposeRequest,
    PersonalRuleReadWhenNeeded, PersonalRuleShow, PersonalRuleShowRequest, PersonalRulesOverview,
    WebSuggestRequest, WebSuggestResponse,
};

/// A layer is `{"kind":"shared"}`, `{"kind":"tool","tool":NAME}` or
/// `{"kind":"read_when_needed","name":NAME}`. A bare string also works: the
/// layer name `shared` or `read_when_needed`, or a tool's name in any
/// spelling (`claude-code`, `claude_code`, `claudecode`).
#[derive(Debug)]
pub enum PersonalRuleLayerParam {
    Shared,
    Tool { tool: String },
    ReadWhenNeeded { name: Option<String> },
}

#[derive(Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum TaggedLayer {
    Shared,
    Tool {
        /// The exact tool whose personal overlay is being read or proposed.
        tool: String,
    },
    /// A long, situational rule read only when its `When:` applies. Reading
    /// without a name lists them all; editing needs the name.
    ReadWhenNeeded {
        /// Lowercase letters, digits and dashes, for example `pr-proof`.
        #[serde(default)]
        name: Option<String>,
    },
}

/// The schema allows what `Deserialize` accepts: the tagged object, or a bare
/// string (`shared`, `read_when_needed`, or a tool's name in any spelling).
impl schemars::JsonSchema for PersonalRuleLayerParam {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "PersonalRuleLayerParam".into()
    }

    fn json_schema(generator: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "anyOf": [
                {
                    "type": "string",
                    "description": "`shared`, `read_when_needed`, or a tool's name such as `claude-code`."
                },
                generator.subschema_for::<TaggedLayer>()
            ]
        })
    }
}

impl<'de> Deserialize<'de> for PersonalRuleLayerParam {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Input {
            Name(String),
            Tagged(serde_json::Value),
        }
        match Input::deserialize(deserializer)? {
            Input::Name(name) => {
                let key = wenlan_types::personal_rules::tool_name_key(&name);
                Ok(match key.as_str() {
                    "shared" => Self::Shared,
                    "readwhenneeded" => Self::ReadWhenNeeded { name: None },
                    _ => Self::Tool { tool: name },
                })
            }
            Input::Tagged(value) => match serde_json::from_value::<TaggedLayer>(value) {
                Ok(TaggedLayer::Shared) => Ok(Self::Shared),
                Ok(TaggedLayer::Tool { tool }) => Ok(Self::Tool { tool }),
                Ok(TaggedLayer::ReadWhenNeeded { name }) => Ok(Self::ReadWhenNeeded { name }),
                Err(error) => Err(serde::de::Error::custom(error)),
            },
        }
    }
}

impl PersonalRuleLayerParam {
    fn into_layer(self) -> Option<PersonalRuleLayer> {
        match self {
            Self::Shared => Some(PersonalRuleLayer::Shared),
            Self::Tool { tool } => Some(PersonalRuleLayer::Tool { tool }),
            Self::ReadWhenNeeded { name } => {
                name.map(|name| PersonalRuleLayer::ReadWhenNeeded { name })
            }
        }
    }
}

/// The read-when-needed rules and where each one's text is delivered.
#[derive(Debug, serde::Serialize, Deserialize)]
pub struct ReadWhenNeededList {
    pub read_when_needed: Vec<ReadWhenNeededItem>,
}

/// What an agent needs to pick a rule. The text comes from a read that names
/// it: listing every text at once can outgrow what an AI tool shows.
#[derive(Debug, serde::Serialize, Deserialize)]
pub struct ReadWhenNeededItem {
    pub name: String,
    pub when: String,
    #[serde(default)]
    pub only: Vec<String>,
    pub path: String,
}

impl From<PersonalRuleReadWhenNeeded> for ReadWhenNeededItem {
    fn from(rule: PersonalRuleReadWhenNeeded) -> Self {
        Self {
            name: rule.name,
            when: rule.when,
            only: rule.only,
            path: rule.path,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReadPersonalRulesParams {
    /// Required. Choose `shared`, `tool` or `read_when_needed`; do not infer a
    /// layer. Send `{"kind":"shared"}` or just `"shared"`; for one tool,
    /// `{"kind":"tool","tool":"claude-code"}` or just `"claude-code"`.
    /// `read_when_needed` without a name lists those rules.
    pub layer: PersonalRuleLayerParam,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PersonalRuleEditParam {
    /// Required. Choose `shared`, `tool` or `read_when_needed`; do not infer a
    /// layer.
    pub layer: PersonalRuleLayerParam,
    /// Complete replacement text for this layer. A plain change goes on at
    /// once and the person is told after, with Undo; one that needs the
    /// person waits (see the reply's `told` line). For `read_when_needed` it is a `When:`
    /// line, an optional `Only:` line of tool ids, a blank line, then the text.
    pub text: String,
    /// Delete this `read_when_needed` rule. Leave `text` empty.
    #[serde(default)]
    pub remove: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProposePersonalRulesParams {
    /// All edits from this request, grouped into one plan and one diff.
    #[serde(default)]
    pub edits: Vec<PersonalRuleEditParam>,
    /// Preview moving approved every-Space rules from pages. Supply no edits.
    #[serde(default)]
    pub merge_pages: bool,
    /// Web only, and then required: the whole edited shared rules block,
    /// with or without its begin and end marker lines.
    #[serde(default)]
    pub rules_block: Option<String>,
    /// The `version` from the read_personal_rules this edit was made on: of the
    /// shared layer when that is among the edits, else of the only edit's
    /// layer. Required on the web.
    #[serde(default)]
    pub base_version: Option<String>,
}

/// The whole shared text a proposal sends, if it changes that layer.
pub(super) fn shared_text(params: &ProposePersonalRulesParams) -> Option<String> {
    params
        .edits
        .iter()
        .find(|edit| matches!(edit.layer, PersonalRuleLayerParam::Shared))
        .map(|edit| edit.text.clone())
}

/// A plan with a note for the AI tool when the plan removes lines.
#[derive(serde::Serialize)]
struct ProposedPlan<'a> {
    #[serde(flatten)]
    plan: &'a PersonalRulePlan,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<String>,
}

fn removed_lines_warning(plan: &PersonalRulePlan) -> Option<String> {
    let removed = plan.removed_line_count();
    if removed == 0 {
        return None;
    }
    let (n, s) = (removed, if removed == 1 { "" } else { "s" });
    if plan.applied {
        return Some(format!(
            "This change took out or reworded {n} of the person's lines; tell them which. They can undo it."
        ));
    }
    Some(format!(
        "This text removes {n} existing line{s} the person had. If you meant to add a rule, send \
         it again as the whole text from read_personal_rules with your new line added."
    ))
}

fn invalid_layer(layer: &PersonalRuleLayer) -> bool {
    match layer {
        PersonalRuleLayer::Shared => false,
        PersonalRuleLayer::Tool { tool } => tool.trim().is_empty(),
        PersonalRuleLayer::ReadWhenNeeded { name } => name.trim().is_empty(),
    }
}

fn read_when_needed_label(layer: &str) -> Option<&str> {
    let name = layer.strip_prefix("read-when-needed:")?;
    (!name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-'))
    .then_some(name)
}

fn credential_message(reason: &str) -> Option<String> {
    let detail = reason.strip_prefix("personal_rule_credential: layer=")?;
    let (layer, line) = detail.split_once(" line=")?;
    if let Some(name) = read_when_needed_label(layer) {
        let line = line.parse::<usize>().ok().filter(|line| *line > 0)?;
        return Some(format!(
            "Possible credential in the read-when-needed rule {name} on line {line}. No rule change was applied."
        ));
    }
    if !matches!(
        layer,
        "shared"
            | "claudecode"
            | "codexcli"
            | "geminicli"
            | "antigravity-ide"
            | "copilotcli"
            | "cursor"
            | "opencode"
            | "musecode"
    ) {
        return None;
    }
    let line = line.parse::<usize>().ok().filter(|line| *line > 0)?;
    Some(format!(
        "Possible credential in the {layer} rule layer on line {line}. No rule change was applied."
    ))
}

/// Longest a plan call waits for the daemon, which refuses well before this
/// when it is busy. Past it the call says so instead of waiting on silently.
pub(crate) const PLAN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(90);

/// What a plan call says when the daemon gave no answer by [`PLAN_DEADLINE`].
pub(crate) const PLAN_NO_ANSWER: &str =
    "Wenlan did not answer in time. The change may still go on by itself, or wait for the person to review it. \
     read_personal_rules shows the rules as they are now; check there before sending the same change again.";

/// `call`, or [`WenlanError::NoAnswer`] once [`PLAN_DEADLINE`] has passed.
async fn within_plan_deadline<R>(
    call: impl std::future::Future<Output = Result<R, WenlanError>>,
) -> Result<R, WenlanError> {
    within(PLAN_DEADLINE, call).await
}

async fn within<R>(
    deadline: std::time::Duration,
    call: impl std::future::Future<Output = Result<R, WenlanError>>,
) -> Result<R, WenlanError> {
    tokio::time::timeout(deadline, call)
        .await
        .unwrap_or(Err(WenlanError::NoAnswer))
}

/// [`safe_daemon_error`] for a plan call, which also says when no answer came.
fn plan_error(error: WenlanError, fallback: &str) -> String {
    match error {
        WenlanError::NoAnswer => PLAN_NO_ANSWER.to_owned(),
        error => safe_daemon_error(error, fallback),
    }
}

fn safe_daemon_error(error: WenlanError, fallback: &str) -> String {
    match error {
        WenlanError::Api {
            reason: Some(reason),
            ..
        } => credential_message(&reason).or_else(|| {
            // A refused change says nothing was applied; a refused read
            // doesn't, and neither does a reason that already says so.
            let applied = if fallback.contains("No rule change was applied")
                && !reason.ends_with("nothing changed.")
            {
                " No rule change was applied."
            } else {
                ""
            };
            // A tool that needs review first: which tool, and that the
            // person answers it; the file and reason stay with the person.
            if let Some(opening) =
                wenlan_types::personal_rules::refusal::needs_review_first(&reason)
            {
                return Some(format!(
                    "{opening} Only the person can answer it, with `wenlan rules review` or in the Wenlan app.{applied}"
                ));
            }
            wenlan_types::personal_rules::refusal::is_fixed(&reason)
                .then(|| format!("{reason}{applied}"))
        }),
        _ => None,
    }
    .unwrap_or_else(|| fallback.to_owned())
}

/// The rules without who set each line and when: no AI tool acts on it, and in
/// a chat it would take as much room as the rules, on every turn.
fn rules_as_read(read: impl Serialize) -> Result<CallToolResult, McpError> {
    let mut read = serde_json::to_value(read)
        .map_err(|error| McpError::internal_error(error.to_string(), None))?;
    if let Some(fields) = read.as_object_mut() {
        fields.remove("origins");
    }
    query_success(read)
}

impl WenlanMcpServer {
    /// The change went on, so the tool now knows the shared rules as it sent them.
    pub(super) fn knows_shared_rules(&self, sent: Option<String>) {
        if let Some(text) = sent {
            self.last_reads.forget(WAITING_RULES);
            self.last_reads.saw(SHARED_RULES, "", &text);
        }
    }

    pub async fn read_personal_rules_impl(
        &self,
        params: ReadPersonalRulesParams,
    ) -> Result<CallToolResult, McpError> {
        // Reading is also open to the owner's own whole-library web AI app,
        // so cloud sessions follow the same rules.
        if self.transport != super::TransportMode::Stdio && !self.owner_web_reads_personal_rules() {
            return Err(McpError::invalid_params(
                "Personal rules are available only through local stdio MCP.",
                None,
            ));
        }
        let Some(layer) = params.layer.into_layer() else {
            return match self
                .client
                .get::<PersonalRulesOverview>("/api/rules/personal/overview")
                .await
            {
                Ok(overview) => query_success(ReadWhenNeededList {
                    read_when_needed: overview
                        .read_when_needed
                        .into_iter()
                        .map(Into::into)
                        .collect(),
                }),
                Err(error) => Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(safe_daemon_error(
                        error,
                        "Wenlan could not list the read-when-needed rules. No rule text was returned.",
                    )),
                ])),
            };
        };
        let request = PersonalRuleShowRequest { layer };
        if invalid_layer(&request.layer) {
            return Err(McpError::invalid_params(
                "Choose a named tool for the tool layer.",
                None,
            ));
        }
        match self
            .client
            .post::<_, PersonalRuleShow>("/api/rules/personal/show?read=true", &request)
            .await
        {
            Ok(value) => {
                let mut result = if matches!(request.layer, PersonalRuleLayer::Shared) {
                    self.last_reads
                        .saw(SHARED_RULES, &value.version, &value.text);
                    rules_as_read(self.start_read(value).await)?
                } else {
                    self.last_reads
                        .saw(&rule_name(&request.layer), &value.version, &value.text);
                    rules_as_read(value)?
                };
                self.add_applied_changes(&mut result).await;
                Ok(result)
            }
            // Avoid relaying daemon response text, which could contain rule
            // contents or credential-shaped text.
            Err(error) => {
                let told = safe_daemon_error(
                    error,
                    "Wenlan could not read that personal-rules layer. No rule text was returned.",
                );
                if told == wenlan_types::personal_rules::refusal::NO_SUCH_RULE {
                    // Gone: it can be made again, on no older text.
                    self.last_reads.not_shown(&rule_name(&request.layer));
                }
                Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(told),
                ]))
            }
        }
    }

    /// "Changes Wenlan made": the rules it added or took out by itself, so the
    /// AI tool does not treat them as the person's own words (UX-SKILL-51).
    /// Best effort: a read that cannot list them still returns the rules.
    async fn add_applied_changes(&self, result: &mut CallToolResult) {
        let Ok(changes) = self
            .client
            .get::<wenlan_types::rulesync::AppliedChanges>("/api/rules/personal/applied")
            .await
        else {
            return;
        };
        if let Some(text) = applied_changes_text(&changes) {
            result.content.push(rmcp::model::ContentBlock::text(text));
        }
    }

    pub async fn propose_personal_rules_impl(
        &self,
        params: ProposePersonalRulesParams,
    ) -> Result<CallToolResult, McpError> {
        self.propose_personal_rules_from(params, &Extensions::new())
            .await
    }

    /// [`Self::propose_personal_rules_impl`] for one call, whose HTTP request
    /// parts (in `extensions`) name the web app making it.
    pub async fn propose_personal_rules_from(
        &self,
        params: ProposePersonalRulesParams,
        extensions: &Extensions,
    ) -> Result<CallToolResult, McpError> {
        let web = self.transport == super::TransportMode::Http;
        if web && !self.owner_web_reads_personal_rules() {
            return Err(McpError::invalid_params(
                "Personal rules are available only through local stdio MCP.",
                None,
            ));
        }
        if web {
            if params.merge_pages {
                return Err(McpError::invalid_params(
                    "Preview the page-rule move in the Wenlan app.",
                    None,
                ));
            }
            if !params.edits.is_empty() {
                return Err(McpError::invalid_params(
                    "Send the edited rules block as rules_block, not edits.",
                    None,
                ));
            }
            let (Some(block), Some(base_version)) = (params.rules_block, params.base_version)
            else {
                return Err(McpError::invalid_params(
                    "Send rules_block and the base_version from your last read_personal_rules.",
                    None,
                ));
            };
            return self
                .web_suggest(
                    &WebSuggestRequest::Rules {
                        block,
                        base_version,
                    },
                    extensions,
                )
                .await;
        }
        if params.rules_block.is_some() {
            return Err(McpError::invalid_params(
                "rules_block is only for web connections; send edits.",
                None,
            ));
        }
        if params.merge_pages {
            if !params.edits.is_empty() {
                return Err(McpError::invalid_params(
                    "Preview the page-rule move on its own, without layer edits.",
                    None,
                ));
            }
            return match within_plan_deadline(
                self.client.get::<Option<PersonalRulePlan>>(
                    "/api/rules/personal/merge-pages?with_also=true",
                ),
            )
            .await
            {
                Ok(Some(plan)) => query_success(plan),
                Ok(None) => query_success(serde_json::json!({"page_merge_pending": false})),
                Err(error) => Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(plan_error(
                        error,
                        "Wenlan could not preview the move. No rules changed.",
                    )),
                ])),
            };
        }
        if params.edits.is_empty() {
            return Err(McpError::invalid_params(
                "Provide at least one layer edit; no plan was created.",
                None,
            ));
        }
        let sent = shared_text(&params);
        let mut edits = Vec::new();
        for edit in params.edits {
            let Some(layer) = edit.layer.into_layer() else {
                return Err(McpError::invalid_params(
                    "Name every read-when-needed rule you edit.",
                    None,
                ));
            };
            if edit.remove
                && (!matches!(layer, PersonalRuleLayer::ReadWhenNeeded { .. })
                    || !edit.text.is_empty())
            {
                return Err(McpError::invalid_params(
                    "Remove applies only to a read-when-needed rule, with empty text.",
                    None,
                ));
            }
            edits.push(PersonalRuleEdit {
                layer,
                text: edit.text,
                remove: edit.remove,
            });
        }
        if edits.iter().any(|edit| invalid_layer(&edit.layer)) {
            return Err(McpError::invalid_params(
                "Choose a named tool for every tool-layer edit and a name for every read-when-needed edit.",
                None,
            ));
        }
        if sent.is_some() && self.last_reads.waiting().is_some() {
            let layer = PersonalRuleLayer::Shared;
            let shown = self
                .client
                .post::<_, PersonalRuleShow>(
                    "/api/rules/personal/show",
                    &PersonalRuleShowRequest { layer },
                )
                .await;
            if let Ok(today) = shown {
                self.last_reads.waiting_went_on(&today.text);
            }
        }
        let shared_read = match &sent {
            Some(_) => self
                .last_reads
                .base(SHARED_RULES, params.base_version.as_deref()),
            None => Ok(None),
        };
        let shared_read = match shared_read {
            Ok(read) => read.map(|read| read.text),
            Err(told) => {
                return Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(told),
                ]))
            }
        };
        let mut other_reads = Vec::new();
        for edit in &edits {
            if edit.layer == PersonalRuleLayer::Shared {
                continue;
            }
            let named = params.base_version.as_deref().filter(|_| edits.len() == 1);
            match self.last_reads.base(&rule_name(&edit.layer), named) {
                Ok(read) => other_reads.extend(read.map(|read| PersonalRuleEdit {
                    layer: edit.layer.clone(),
                    text: read.text,
                    remove: false,
                })),
                Err(told) => {
                    let told = if edits.len() == 1 {
                        told
                    } else {
                        ONE_AT_A_TIME
                    };
                    return Ok(CallToolResult::error(vec![
                        rmcp::model::ContentBlock::text(told),
                    ]));
                }
            }
        }
        let mut request = PersonalRuleProposeRequest {
            edits,
            shared_read,
            other_reads,
        };
        let mut answer = self.post_proposal(&request).await;
        // A daemon from before one of these fields refuses the whole request.
        let refused =
            |answer: &Result<_, _>| matches!(answer, Err(WenlanError::Api { status: 422, .. }));
        if refused(&answer) && !std::mem::take(&mut request.other_reads).is_empty() {
            answer = self.post_proposal(&request).await;
        }
        if refused(&answer) && request.shared_read.take().is_some() {
            answer = self.post_proposal(&request).await;
        }
        match answer {
            Ok(plan) => {
                if plan.applied {
                    self.knows_shared_rules(sent);
                    for edit in &request.edits {
                        let name = rule_name(&edit.layer);
                        if edit.remove {
                            self.last_reads.forget(&name);
                        } else if edit.layer != PersonalRuleLayer::Shared {
                            // Wenlan can store it tidied up.
                            let stored = plan.changes.iter().find(|change| {
                                rule_name(&change.layer) == name
                            });
                            let text = stored.map_or(&edit.text, |change| &change.after);
                            self.last_reads.saw(&name, "", text);
                        }
                    }
                } else if let Some(sent) = &sent {
                    self.last_reads.waits(sent);
                }
                let warning = removed_lines_warning(&plan);
                query_success(ProposedPlan {
                    plan: &plan,
                    warning,
                })
            }
            // Never echo the submitted text or arbitrary daemon errors. The
            // daemon validates proposals, including credential-shaped lines.
            Err(error) => Ok(CallToolResult::error(vec![rmcp::model::ContentBlock::text(
                plan_error(error, "Wenlan did not return a personal-rules plan. No rule change was applied; retry after checking the daemon.")
            )])),
        }
    }

    async fn post_proposal(
        &self,
        request: &PersonalRuleProposeRequest,
    ) -> Result<PersonalRulePlan, WenlanError> {
        within_plan_deadline(
            self.client
                .post("/api/rules/personal/propose?with_also=true", request),
        )
        .await
    }

    /// File a web app's rule or skill suggestion as a card that waits for
    /// the person. The app name comes only from this call's verified request
    /// header, never from the configured agent name, the model or MCP
    /// initialize; without one nothing is sent.
    pub(crate) async fn web_suggest(
        &self,
        request: &WebSuggestRequest,
        extensions: &Extensions,
    ) -> Result<CallToolResult, McpError> {
        let Some(app) = self.verified_web_app(extensions) else {
            return Ok(CallToolResult::error(vec![
                rmcp::model::ContentBlock::text(NO_VERIFIED_APP),
            ]));
        };
        match self
            .client
            .post_with_header::<_, WebSuggestResponse>(
                WEB_SUGGEST_PATH,
                request,
                WEB_APP_DAEMON_HEADER,
                &app,
            )
            .await
        {
            Ok(response) => query_success(response),
            Err(WenlanError::Api {
                reason: Some(reason),
                ..
            }) if reason.starts_with("web_suggestion_refused:") => {
                let sentence = reason.trim_start_matches("web_suggestion_refused:").trim();
                Ok(CallToolResult::error(vec![
                    rmcp::model::ContentBlock::text(format!(
                        "{sentence} Nothing was sent to the person."
                    )),
                ]))
            }
            Err(_) => Ok(CallToolResult::error(vec![
                rmcp::model::ContentBlock::text(
                    "Wenlan could not file the suggestion. Nothing was sent to the person.",
                ),
            ])),
        }
    }
}

/// Where a web app's suggestion is filed.
pub(crate) const WEB_SUGGEST_PATH: &str = "/api/rules/web/suggest";
/// The header the relay sets to the web app's verified name.
pub(crate) const WEB_APP_HEADER: &str = "x-wenlan-app";
/// Where a web app takes back its own waiting skill suggestions.
pub(crate) const WEB_WITHDRAW_PATH: &str = "/api/rules/web/withdraw";
/// The header the daemon reads that name from.
pub(crate) const WEB_APP_DAEMON_HEADER: &str = "x-wenlan-web-app";
pub(crate) const NO_VERIFIED_APP: &str = "This connection has no verified app name.";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{client::WenlanClient, tools::TransportMode};
    use wiremock::{
        matchers::{body_json, header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    #[test]
    fn a_proposal_that_drops_existing_lines_says_how_many() {
        let plan = |before: &str, after: &str| -> PersonalRulePlan {
            serde_json::from_value(serde_json::json!({
                "id": "p", "expires_at": 1, "proposer": "codex", "blocked_tools": [],
                "changes": [{"layer": {"kind": "shared"}, "before": before,
                    "after": after, "diff": "", "affected_tools": []}]
            }))
            .unwrap()
        };
        let one_line = plan("a\nb\nc", "d");
        let warning = removed_lines_warning(&one_line).expect("a warning");
        assert!(warning.contains("removes 3 existing lines"), "{warning}");
        // Adding a line to the whole text removes nothing.
        assert_eq!(removed_lines_warning(&plan("a\nb", "a\nb\nc")), None);
        assert!(removed_lines_warning(&plan("a\nb", "a"))
            .unwrap()
            .contains("removes 1 existing line the person had."));
        let mut done = plan("a\nb", "a\nc");
        done.applied = true;
        assert!(removed_lines_warning(&done)
            .unwrap()
            .contains("took out or reworded 1 of the person's lines"));
    }

    #[test]
    fn a_layer_may_be_a_bare_name_and_a_tool_in_any_spelling() {
        let layer = |text: &str| -> Option<PersonalRuleLayer> {
            serde_json::from_str::<ReadPersonalRulesParams>(&format!(r#"{{"layer":{text}}}"#))
                .ok()?
                .layer
                .into_layer()
        };
        assert_eq!(layer(r#""shared""#), Some(PersonalRuleLayer::Shared));
        assert_eq!(
            layer(r#"{"kind":"shared"}"#),
            Some(PersonalRuleLayer::Shared)
        );
        for spelling in ["claude-code", "claude_code", "claudecode"] {
            let tool = PersonalRuleLayer::Tool {
                tool: spelling.into(),
            };
            assert_eq!(layer(&format!(r#""{spelling}""#)), Some(tool.clone()));
            assert_eq!(
                layer(&format!(r#"{{"kind":"tool","tool":"{spelling}"}}"#)),
                Some(tool)
            );
        }
        assert!(layer(r#"{"kind":"nonsense"}"#).is_none());
    }

    /// A plan call the daemon never answers ends at the deadline with a
    /// clear sentence, instead of waiting on with nothing shown.
    #[tokio::test]
    async fn a_plan_call_with_no_answer_ends_with_a_clear_sentence() {
        let result = within(
            std::time::Duration::from_millis(50),
            std::future::pending::<Result<(), WenlanError>>(),
        )
        .await;
        let error = result.unwrap_err();
        assert!(matches!(error, WenlanError::NoAnswer));
        assert_eq!(plan_error(error, "fallback"), PLAN_NO_ANSWER);
        let busy = WenlanError::Api {
            status: 409,
            reason: Some(wenlan_types::personal_rules::refusal::RULES_BUSY.to_owned()),
        };
        // The busy sentence already ends "nothing changed": said once.
        assert_eq!(
            plan_error(busy, "No rule change was applied."),
            wenlan_types::personal_rules::refusal::RULES_BUSY
        );
    }

    /// A tool that needs review first: the AI tool is told which tool and
    /// that the person answers it, never the file path or its reason.
    #[test]
    fn a_needs_review_refusal_reaches_the_ai_tool_without_the_file() {
        let refused = WenlanError::Api {
            status: 409,
            reason: Some(
                "Codex needs review first, so this change can't reach it. .codex/AGENTS.md was removed outside Wenlan. Put it back, or keep it removed for this tool. Answer it with `wenlan rules review`."
                    .to_owned(),
            ),
        };
        assert_eq!(
            safe_daemon_error(refused, "No plan. No rule change was applied; retry."),
            "Codex needs review first, so this change can't reach it. Only the person can answer it, with `wenlan rules review` or in the Wenlan app. No rule change was applied."
        );
        let other = WenlanError::Api {
            status: 409,
            reason: Some(
                "/secret/path needs review first, so this change can't reach it.".to_owned(),
            ),
        };
        assert_eq!(safe_daemon_error(other, "fallback"), "fallback");
    }

    #[tokio::test]
    async fn personal_rules_page_merge_preview_only_calls_the_read_endpoint() {
        let mock = MockServer::start().await;
        Mock::given(method("GET")).and(path("/api/rules/personal/merge-pages"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id":"fixture", "expires_at":1, "proposer":"Wenlan pages", "changes":[], "blocked_tools":[],
                "page_merge":{"rule_count":1, "excluded":[], "excludes_space_only":true}
            })))
            .expect(1).mount(&mock).await;
        let result = server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                edits: vec![],
                merge_pages: true,
                rules_block: None,
                base_version: None,
            })
            .await
            .unwrap();
        let plan: PersonalRulePlan =
            serde_json::from_value(result.structured_content.unwrap()).unwrap();
        assert_eq!(plan.page_merge.unwrap().rule_count, 1);
        assert_eq!(mock.received_requests().await.unwrap().len(), 1);
    }

    fn server(url: &str, transport: TransportMode) -> WenlanMcpServer {
        WenlanMcpServer::new(
            WenlanClient::new(url.into()),
            transport,
            "codex".into(),
            None,
        )
    }

    #[tokio::test]
    async fn read_uses_explicit_layer_and_typed_response() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/show"))
            .and(wiremock::matchers::query_param("read", "true"))
            .and(header("x-agent-name", "codex"))
            .and(body_json(
                serde_json::json!({"layer":{"kind":"tool","tool":"claude"}}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "layer":{"kind":"tool","tool":"claude"},
                "text":"Keep changes small.",
                "origins":[null],
                "affected_tools":["claude"]
            })))
            .mount(&mock)
            .await;

        let result = server(&mock.uri(), TransportMode::Stdio)
            .read_personal_rules_impl(ReadPersonalRulesParams {
                layer: PersonalRuleLayerParam::Tool {
                    tool: "claude".into(),
                },
            })
            .await
            .unwrap();
        // Who set each line stays out of the chat.
        let value = result.structured_content.unwrap();
        assert_eq!(value["text"], "Keep changes small.");
        assert_eq!(value["affected_tools"], serde_json::json!(["claude"]));
        assert!(value.get("origins").is_none(), "{value}");
    }

    #[tokio::test]
    async fn proposal_sends_multiple_layers_as_one_typed_plan_and_never_applies() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .and(body_json(serde_json::json!({"edits":[
                {"layer":{"kind":"shared"},"text":"Shared rule."},
                {"layer":{"kind":"tool","tool":"codex"},"text":"Tool rule."}
            ]})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id":"plan_1","expires_at":2000000000,"proposer":"codex",
                "changes":[
                    {"layer":{"kind":"shared"},"before":"","after":"Shared rule.","diff":"+Shared rule.","affected_tools":["codex","claude"]},
                    {"layer":{"kind":"tool","tool":"codex"},"before":"","after":"Tool rule.","diff":"+Tool rule.","affected_tools":["codex"]}
                ],"blocked_tools":[]
            })))
            .mount(&mock)
            .await;

        let result = server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                merge_pages: false,
                rules_block: None,
                base_version: None,
                edits: vec![
                    PersonalRuleEditParam {
                        layer: PersonalRuleLayerParam::Shared,
                        text: "Shared rule.".into(),
                        remove: false,
                    },
                    PersonalRuleEditParam {
                        layer: PersonalRuleLayerParam::Tool {
                            tool: "codex".into(),
                        },
                        text: "Tool rule.".into(),
                        remove: false,
                    },
                ],
            })
            .await
            .unwrap();
        let plan: PersonalRulePlan =
            serde_json::from_value(result.structured_content.unwrap()).unwrap();
        assert_eq!(plan.id, "plan_1");
        assert_eq!(plan.changes.len(), 2);
        assert_eq!(mock.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn proposal_errors_do_not_echo_unvalidated_text_or_daemon_body() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .respond_with(
                ResponseTemplate::new(400)
                    .set_body_string("credential rejected: sk-live-this-must-not-escape"),
            )
            .mount(&mock)
            .await;
        let result = server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                merge_pages: false,
                rules_block: None,
                base_version: None,
                edits: vec![PersonalRuleEditParam {
                    layer: PersonalRuleLayerParam::Shared,
                    text: "sk-live-this-must-not-escape".into(),
                    remove: false,
                }],
            })
            .await
            .unwrap();
        let output = result
            .content
            .iter()
            .filter_map(|c| match c {
                rmcp::model::ContentBlock::Text(t) => Some(t.text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert!(!output.contains("sk-live-this-must-not-escape"));
        assert!(output.contains("No rule change was applied"));
    }

    /// The daemon's real refusal body, through the client's reason filter:
    /// the AI tool learns which tool needs review, never the file.
    #[tokio::test]
    async fn a_needs_review_refusal_from_the_daemon_reaches_the_ai_tool() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
                "error": "Codex needs review first, so this change can't reach it. .codex/AGENTS.md was removed outside Wenlan. Put it back, or keep it removed for this tool. Answer it with `wenlan rules review`."
            })))
            .mount(&mock)
            .await;
        let result = server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                merge_pages: false,
                rules_block: None,
                base_version: None,
                edits: vec![PersonalRuleEditParam {
                    layer: PersonalRuleLayerParam::Shared,
                    text: "A rule".into(),
                    remove: false,
                }],
            })
            .await
            .unwrap();
        let output = result
            .content
            .iter()
            .filter_map(|content| match content {
                rmcp::model::ContentBlock::Text(text) => Some(text.text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert_eq!(
            output,
            "Codex needs review first, so this change can't reach it. Only the person can answer it, with `wenlan rules review` or in the Wenlan app. No rule change was applied."
        );
    }

    /// Rules sent back unchanged are not a broken daemon.
    #[tokio::test]
    async fn rules_sent_back_unchanged_are_told_so() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
                "error": wenlan_types::personal_rules::refusal::RULES_ALREADY_SAY_THIS
            })))
            .mount(&mock)
            .await;
        let result = server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                merge_pages: false,
                rules_block: None,
                base_version: None,
                edits: vec![PersonalRuleEditParam {
                    layer: PersonalRuleLayerParam::Shared,
                    text: "- Keep replies short.\n".into(),
                    remove: false,
                }],
            })
            .await
            .unwrap();
        let rmcp::model::ContentBlock::Text(output) = &result.content[0] else {
            panic!("{result:?}");
        };
        assert_eq!(
            output.text,
            "The rules already say this, so nothing changed."
        );
    }

    #[tokio::test]
    async fn credential_refusal_reports_only_the_validated_layer_and_line() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
                "error": "personal_rule_credential: layer=shared line=2"
            })))
            .mount(&mock)
            .await;
        let result = server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                merge_pages: false,
                rules_block: None,
                base_version: None,
                edits: vec![PersonalRuleEditParam {
                    layer: PersonalRuleLayerParam::Shared,
                    text: "Unreturned submitted text".into(),
                    remove: false,
                }],
            })
            .await
            .unwrap();
        let output = result
            .content
            .iter()
            .filter_map(|content| match content {
                rmcp::model::ContentBlock::Text(text) => Some(text.text.as_str()),
                _ => None,
            })
            .collect::<String>();
        assert!(output.contains("shared rule layer on line 2"));
        assert!(!output.contains("Unreturned submitted text"));
        assert!(credential_message("personal_rule_credential: layer=secret line=2").is_none());
    }

    /// Wenlan is told what the AI tool last knew of the shared rules, so a
    /// rule another tool added since does not leave with its edit.
    #[tokio::test]
    async fn a_shared_edit_carries_the_rules_the_tool_last_knew() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/show"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "layer": {"kind": "shared"}, "text": "- a\n", "origins": [null],
                "affected_tools": ["codexcli"]
            })))
            .mount(&mock)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": "p", "expires_at": 1, "proposer": "codex", "changes": [],
                "blocked_tools": [], "warnings": [], "applied": true
            })))
            .mount(&mock)
            .await;
        let server = server(&mock.uri(), TransportMode::Stdio);
        let shared = |text: &str| ProposePersonalRulesParams {
            merge_pages: false,
            edits: vec![PersonalRuleEditParam {
                layer: PersonalRuleLayerParam::Shared,
                text: text.into(),
                remove: false,
            }],
            rules_block: None,
            base_version: None,
        };
        let send = |text: &'static str| server.propose_personal_rules_impl(shared(text));
        send("- never read\n").await.unwrap();
        server
            .read_personal_rules_impl(ReadPersonalRulesParams {
                layer: PersonalRuleLayerParam::Shared,
            })
            .await
            .unwrap();
        send("- a\n- b\n").await.unwrap();
        send("- a\n- b\n- c\n").await.unwrap();
        let known: Vec<_> = mock
            .received_requests()
            .await
            .unwrap()
            .iter()
            .filter(|request| request.url.path().ends_with("/propose"))
            .map(|request| request.body_json::<serde_json::Value>().unwrap()["shared_read"].clone())
            .collect();
        assert_eq!(
            known,
            [serde_json::Value::Null, "- a\n".into(), "- a\n- b\n".into()]
        );
    }

    /// UX-CHAT-19: chats sharing one connection read different rules. An edit
    /// reaches Wenlan only with the text it says it was made on.
    #[tokio::test]
    async fn ux_chat_19_an_edit_names_its_text_once_two_were_read() {
        let mock = MockServer::start().await;
        let server = server(&mock.uri(), TransportMode::Stdio);
        for (version, text) in [("v1", "- a\n"), ("v2", "- a\n- b\n")] {
            let _read = Mock::given(method("POST"))
                .and(path("/api/rules/personal/show"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "layer": {"kind": "shared"}, "text": text, "version": version,
                    "origins": [], "affected_tools": []
                })))
                .mount_as_scoped(&mock)
                .await;
            let layer = PersonalRuleLayerParam::Shared;
            let params = ReadPersonalRulesParams { layer };
            server.read_personal_rules_impl(params).await.unwrap();
        }
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id": "p", "expires_at": 1, "proposer": "codex", "changes": [],
                "blocked_tools": [], "warnings": []
            })))
            .mount(&mock)
            .await;
        for (version, told) in [
            (None, Some(super::super::last_reads::WHICH_READ)),
            (Some("v9"), Some(super::super::last_reads::BASE_NOT_READ)),
            (Some("v1"), None),
        ] {
            let params = serde_json::from_value(serde_json::json!({
                "edits": [{"layer": "shared", "text": "- a\n- c\n"}], "base_version": version,
            }))
            .unwrap();
            let answer = server.propose_personal_rules_impl(params).await.unwrap();
            let shown = format!("{:?}", answer.content);
            assert_eq!(told.is_some(), answer.is_error == Some(true), "{shown}");
            assert!(told.is_none_or(|told| shown.contains(told)), "{shown}");
        }
        let requests = mock.received_requests().await.unwrap();
        let sent: Vec<_> = requests
            .iter()
            .filter(|request| request.url.path().ends_with("/propose"))
            .map(|request| request.body_json::<serde_json::Value>().unwrap()["shared_read"].clone())
            .collect();
        assert_eq!(sent, ["- a\n"]);
    }

    /// UX-CHAT-19: an edit of one tool's rules, or of a read-when-needed rule,
    /// reaches Wenlan with the text it was made on.
    #[tokio::test]
    async fn ux_chat_19_an_edit_of_another_layer_brings_the_text_it_was_made_on() {
        for layer in [
            serde_json::json!({"kind": "tool", "tool": "claude-code"}),
            serde_json::json!({"kind": "read_when_needed", "name": "commits"}),
        ] {
            // The same tool under another of its names.
            let edited = serde_json::from_str::<serde_json::Value>(
                &layer.to_string().replace("claude-code", "claude"),
            )
            .unwrap();
            let mock = MockServer::start().await;
            let server = server(&mock.uri(), TransportMode::Stdio);
            for (version, text) in [("v1", "- a\n"), ("v2", "- a\n- b\n")] {
                let _read = Mock::given(method("POST"))
                    .and(path("/api/rules/personal/show"))
                    .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                        "layer": layer, "text": text, "version": version,
                        "origins": [], "affected_tools": []
                    })))
                    .mount_as_scoped(&mock)
                    .await;
                let read = serde_json::from_value(serde_json::json!({ "layer": layer })).unwrap();
                server.read_personal_rules_impl(read).await.unwrap();
            }
            Mock::given(method("POST"))
                .and(path("/api/rules/personal/propose"))
                .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                    "id": "p", "expires_at": 1, "proposer": "codex", "changes": [],
                    "blocked_tools": [], "warnings": []
                })))
                .mount(&mock)
                .await;
            for (version, told) in [
                (None, Some(super::super::last_reads::WHICH_READ)),
                (Some("v1"), None),
            ] {
                let params = serde_json::from_value(serde_json::json!({
                    "edits": [{"layer": edited, "text": "- a\n- c\n"}], "base_version": version,
                }))
                .unwrap();
                let answer = server.propose_personal_rules_impl(params).await.unwrap();
                let shown = format!("{:?}", answer.content);
                assert_eq!(told.is_some(), answer.is_error == Some(true), "{shown}");
                assert!(told.is_none_or(|told| shown.contains(told)), "{shown}");
            }
            let requests = mock.received_requests().await.unwrap();
            let sent: Vec<_> = requests
                .iter()
                .filter(|request| request.url.path().ends_with("/propose"))
                .map(|request| request.body_json::<serde_json::Value>().unwrap())
                .collect();
            assert_eq!(sent.len(), 1);
            assert_eq!(sent[0]["other_reads"][0]["text"], "- a\n");
            // Another tool deleted it: once a read says so, it can be made again.
            Mock::given(method("POST"))
                .and(path("/api/rules/personal/show"))
                .respond_with(ResponseTemplate::new(409).set_body_json(serde_json::json!({
                    "error": wenlan_types::personal_rules::refusal::NO_SUCH_RULE
                })))
                .mount(&mock)
                .await;
            let read = serde_json::from_value(serde_json::json!({ "layer": layer })).unwrap();
            let gone = server.read_personal_rules_impl(read).await.unwrap();
            assert!(format!("{:?}", gone.content).contains("does not exist"));
            for version in [None, Some("v1")] {
                let params = serde_json::from_value(serde_json::json!({
                    "edits": [{"layer": edited, "text": "- c\n"}], "base_version": version,
                }))
                .unwrap();
                let answer = server.propose_personal_rules_impl(params).await.unwrap();
                assert_ne!(answer.is_error, Some(true), "{:?}", answer.content);
            }
        }
    }

    #[tokio::test]
    async fn a_fixed_rule_state_refusal_reaches_the_ai_and_free_text_does_not() {
        for (reason, shown) in [
            (
                "Codex keeps its own version of its rule file, so Wenlan doesn't change it. Only the person, not an AI tool, can use the shared rules again in Codex: in the Wenlan app, or with `wenlan rules use-shared-again codex` in their own terminal.",
                true,
            ),
            (
                "Claude Code: the rule change conflicts with its edit waiting for review. Answer that card first.",
                true,
            ),
            (
                "A setup write is pending. Finish or undo it before changing rules.",
                true,
            ),
            // A made-up tool name or extra text is not a fixed refusal.
            (
                "/Users/someone/secret: the rule change conflicts with its edit waiting for review. Answer that card first.",
                false,
            ),
            (
                "Codex: the rule change conflicts with a local edit at /Users/someone/.codex/AGENTS.md",
                false,
            ),
        ] {
            let mock = MockServer::start().await;
            Mock::given(method("POST"))
                .and(path("/api/rules/personal/propose"))
                .respond_with(
                    ResponseTemplate::new(409).set_body_json(serde_json::json!({ "error": reason })),
                )
                .mount(&mock)
                .await;
            let result = server(&mock.uri(), TransportMode::Stdio)
                .propose_personal_rules_impl(ProposePersonalRulesParams {
                    merge_pages: false,
                    edits: vec![PersonalRuleEditParam {
                        layer: PersonalRuleLayerParam::Shared,
                        text: "Unreturned submitted text".into(),
                        remove: false,
                    }],
                    rules_block: None,
                    base_version: None,
                })
                .await
                .unwrap();
            let output = result
                .content
                .iter()
                .filter_map(|content| match content {
                    rmcp::model::ContentBlock::Text(text) => Some(text.text.as_str()),
                    _ => None,
                })
                .collect::<String>();
            assert_eq!(output.contains(reason), shown, "{reason}");
            assert!(!output.contains("/Users/someone"), "{output}");
            assert!(output.contains("No rule change was applied"), "{output}");
            assert!(!output.contains("Unreturned submitted text"));
        }
    }

    #[tokio::test]
    async fn rules_tools_refuse_remote_transport_before_request() {
        let mock = MockServer::start().await;
        let result = server(&mock.uri(), TransportMode::Http)
            .read_personal_rules_impl(ReadPersonalRulesParams {
                layer: PersonalRuleLayerParam::Shared,
            })
            .await;
        assert!(result.is_err());
        let result = server(&mock.uri(), TransportMode::Http)
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                edits: vec![],
                merge_pages: false,
                rules_block: None,
                base_version: None,
            })
            .await;
        assert!(result.is_err());
        assert!(mock.received_requests().await.unwrap().is_empty());
    }

    /// The owner's whole-library web connection, named implicitly (as the
    /// hosted server names it), so only the relay's header can name the app.
    fn web_owner(url: &str) -> WenlanMcpServer {
        WenlanMcpServer::new_with_identity(
            WenlanClient::new(url.into()),
            TransportMode::Http,
            crate::client::AgentIdentity::new("remote-mcp".into(), false),
            None,
        )
        .with_tool_profile(crate::tools::ToolProfile::WebWrite)
    }

    /// The HTTP request parts of one call, with these headers.
    pub(crate) fn request_from(headers: &[(&str, &str)]) -> Extensions {
        let mut request = http::Request::builder();
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        let mut extensions = Extensions::new();
        extensions.insert(request.body(()).unwrap().into_parts().0);
        extensions
    }

    fn rules_suggestion() -> ProposePersonalRulesParams {
        ProposePersonalRulesParams {
            edits: vec![],
            merge_pages: false,
            rules_block: Some("Check the source.".into()),
            base_version: Some("v1".into()),
        }
    }

    fn text(result: &CallToolResult) -> String {
        match &result.content[0] {
            rmcp::model::ContentBlock::Text(text) => text.text.clone(),
            _ => panic!("expected text"),
        }
    }

    #[tokio::test]
    async fn ux_skill_36_web_rules_suggestion_names_the_app_from_the_request_header() {
        let _env = crate::lock_state::ENV_LOCK.lock().await;
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(WEB_SUGGEST_PATH))
            .and(header("x-wenlan-web-app", "Muse"))
            .and(body_json(serde_json::json!({
                "kind": "rules", "block": "Check the source.", "base_version": "v1"
            })))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "content_hash": "0123456789abcdef", "status": "pending",
                "card_id": "plan_1", "base_changed": false, "duplicate": false
            })))
            .expect(1)
            .mount(&mock)
            .await;
        let web = web_owner(&mock.uri());
        assert!(web
            .visible_tools()
            .iter()
            .any(|tool| tool.name == "propose_personal_rules"));
        let result = web
            .propose_personal_rules_from(
                rules_suggestion(),
                &request_from(&[("x-wenlan-app", "Muse")]),
            )
            .await
            .unwrap();
        let filed: WebSuggestResponse =
            serde_json::from_value(result.structured_content.unwrap()).unwrap();
        assert_eq!(filed.card_id, "plan_1");
        assert_eq!(
            filed.status,
            wenlan_types::personal_rules::WebSuggestionStatus::Pending
        );

        // The old plan shape and a page-rule preview are refused on web, and
        // both rules_block and base_version are needed.
        for params in [
            ProposePersonalRulesParams {
                edits: vec![PersonalRuleEditParam {
                    layer: PersonalRuleLayerParam::Shared,
                    text: "Check the source.".into(),
                    remove: false,
                }],
                ..rules_suggestion()
            },
            ProposePersonalRulesParams {
                merge_pages: true,
                ..rules_suggestion()
            },
            ProposePersonalRulesParams {
                base_version: None,
                ..rules_suggestion()
            },
            ProposePersonalRulesParams {
                rules_block: None,
                ..rules_suggestion()
            },
        ] {
            assert!(web
                .propose_personal_rules_from(params, &request_from(&[("x-wenlan-app", "Muse")]))
                .await
                .is_err());
        }
        // Over stdio the web-only fields are refused and the plan path is
        // otherwise unchanged.
        assert!(server(&mock.uri(), TransportMode::Stdio)
            .propose_personal_rules_impl(rules_suggestion())
            .await
            .is_err());
        assert_eq!(mock.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn ux_skill_36_web_suggestion_without_a_verified_app_sends_nothing() {
        let _env = crate::lock_state::ENV_LOCK.lock().await;
        let mock = MockServer::start().await;
        let web = web_owner(&mock.uri());
        for request in [
            Extensions::new(),
            request_from(&[]),
            request_from(&[("x-wenlan-app", "Muse"), ("x-wenlan-app", "Other")]),
            request_from(&[("x-wenlan-app", "  ")]),
        ] {
            let refused = web
                .propose_personal_rules_from(rules_suggestion(), &request)
                .await
                .unwrap();
            assert_eq!(refused.is_error, Some(true));
            assert_eq!(text(&refused), NO_VERIFIED_APP);
        }
        assert!(mock.received_requests().await.unwrap().is_empty());

        // No configured name stands in for the header: the app's write server
        // runs as `web-ai` for every app, so an explicit --agent-name, like an
        // MCP initialize name, never names the card.
        let explicit = server(&mock.uri(), TransportMode::Http)
            .with_tool_profile(crate::tools::ToolProfile::WebWrite);
        let implicit = web_owner(&mock.uri());
        implicit.agent_identity.observe_mcp_client("claude-ai");
        for server in [explicit, implicit] {
            let refused = server
                .propose_personal_rules_from(rules_suggestion(), &request_from(&[]))
                .await
                .unwrap();
            assert_eq!(text(&refused), NO_VERIFIED_APP);
        }
        assert!(mock.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn ux_skill_36_only_the_owners_whole_library_web_app_reaches_the_suggest_route() {
        let _env = crate::lock_state::ENV_LOCK.lock().await;
        let mock = MockServer::start().await;
        let app = request_from(&[("x-wenlan-app", "Muse")]);
        let pinned = web_owner(&mock.uri()).with_space_pin("Design".into());
        let member = WenlanMcpServer::new_with_identity(
            WenlanClient::new(mock.uri()),
            TransportMode::Http,
            crate::client::AgentIdentity::new("remote-mcp".into(), false)
                .for_team_member("member".into()),
            None,
        )
        .with_tool_profile(crate::tools::ToolProfile::WebWrite);
        let standard = server(&mock.uri(), TransportMode::Http);
        let query = server(&mock.uri(), TransportMode::Http)
            .with_tool_profile(crate::tools::ToolProfile::QueryOnly);
        for remote in [&pinned, &member, &standard, &query] {
            for name in ["read_personal_rules", "propose_personal_rules"] {
                assert!(!remote.visible_tools().iter().any(|tool| tool.name == name));
                assert!(remote.local_only_refusal(name).is_some());
            }
            assert!(remote
                .read_personal_rules_impl(ReadPersonalRulesParams {
                    layer: PersonalRuleLayerParam::Shared,
                })
                .await
                .is_err());
            assert!(remote
                .propose_personal_rules_from(rules_suggestion(), &app)
                .await
                .is_err());
        }
        let web = web_owner(&mock.uri());
        crate::lock_state::with_session_pin(Some("Design".into()), async {
            assert!(!web
                .visible_tools()
                .iter()
                .any(|tool| tool.name == "propose_personal_rules"));
            assert!(web
                .propose_personal_rules_from(rules_suggestion(), &app)
                .await
                .is_err());
        })
        .await;
        assert!(mock.received_requests().await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn ux_skill_36_web_suggestion_refusals_and_a_down_daemon_send_nothing_else() {
        let _env = crate::lock_state::ENV_LOCK.lock().await;
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(WEB_SUGGEST_PATH))
            .respond_with(ResponseTemplate::new(422).set_body_json(serde_json::json!({
                "error": "web_suggestion_refused: The person already declined this exact change."
            })))
            .expect(1)
            .mount(&mock)
            .await;
        let app = request_from(&[("x-wenlan-app", "Muse")]);
        let refused = web_owner(&mock.uri())
            .propose_personal_rules_from(rules_suggestion(), &app)
            .await
            .unwrap();
        assert_eq!(refused.is_error, Some(true));
        assert_eq!(
            text(&refused),
            "The person already declined this exact change. Nothing was sent to the person."
        );
        assert_eq!(mock.received_requests().await.unwrap().len(), 1);

        // Nothing listens on this port: one error, and no other call.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", closed.local_addr().unwrap());
        drop(closed);
        let down = web_owner(&url)
            .propose_personal_rules_from(rules_suggestion(), &app)
            .await
            .unwrap();
        assert_eq!(down.is_error, Some(true));
        assert_eq!(
            text(&down),
            "Wenlan could not file the suggestion. Nothing was sent to the person."
        );
        assert_eq!(mock.received_requests().await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn read_when_needed_without_a_name_lists_items_and_with_a_name_reads_the_document() {
        let mock = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/rules/personal/overview"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "shared":"Never listed.","tools":[],
                "read_when_needed":[{"name":"pr-proof","when":"Before opening a pull request","only":["codexcli"],"path":"/h/.wenlan/rules/pr-proof.md","body":"Show the evidence."}]
            })))
            .expect(1)
            .mount(&mock)
            .await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/show"))
            .and(wiremock::matchers::query_param("read", "true"))
            .and(body_json(
                serde_json::json!({"layer":{"kind":"read_when_needed","name":"pr-proof"}}),
            ))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "layer":{"kind":"read_when_needed","name":"pr-proof"},
                "text":"When: Before opening a pull request\n\nShow the evidence.\n",
                "origins":[],"affected_tools":["codexcli"]
            })))
            .expect(1)
            .mount(&mock)
            .await;
        let listed = server(&mock.uri(), TransportMode::Stdio)
            .read_personal_rules_impl(ReadPersonalRulesParams {
                layer: PersonalRuleLayerParam::ReadWhenNeeded { name: None },
            })
            .await
            .unwrap();
        let listed = listed.structured_content.unwrap();
        assert_eq!(listed["read_when_needed"][0]["name"], "pr-proof");
        assert_eq!(
            listed["read_when_needed"][0]["path"],
            "/h/.wenlan/rules/pr-proof.md"
        );
        assert!(!listed.to_string().contains("Never listed."));
        // The text is one named read away; the list only helps pick.
        assert!(!listed.to_string().contains("Show the evidence."));
        let shown = server(&mock.uri(), TransportMode::Stdio)
            .read_personal_rules_impl(ReadPersonalRulesParams {
                layer: PersonalRuleLayerParam::ReadWhenNeeded {
                    name: Some("pr-proof".into()),
                },
            })
            .await
            .unwrap();
        let shown = shown.structured_content.unwrap();
        let text = shown["text"].as_str().unwrap();
        assert!(text.starts_with("When: Before opening"));
    }

    #[tokio::test]
    async fn proposal_sends_read_when_needed_adds_and_removals_as_typed_edits() {
        let mock = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/api/rules/personal/propose"))
            .and(body_json(serde_json::json!({"edits":[
                {"layer":{"kind":"read_when_needed","name":"pr-proof"},"text":"When: Before a PR\n\nShow it.\n"},
                {"layer":{"kind":"read_when_needed","name":"old"},"text":"","remove":true}
            ]})))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "id":"plan_2","expires_at":2000000000,"proposer":"codex","changes":[],"blocked_tools":[]
            })))
            .expect(1)
            .mount(&mock)
            .await;
        let edit = |name: &str, text: &str, remove| PersonalRuleEditParam {
            layer: PersonalRuleLayerParam::ReadWhenNeeded {
                name: Some(name.into()),
            },
            text: text.into(),
            remove,
        };
        let server = server(&mock.uri(), TransportMode::Stdio);
        let plan = server
            .propose_personal_rules_impl(ProposePersonalRulesParams {
                merge_pages: false,
                rules_block: None,
                base_version: None,
                edits: vec![
                    edit("pr-proof", "When: Before a PR\n\nShow it.\n", false),
                    edit("old", "", true),
                ],
            })
            .await
            .unwrap();
        assert_eq!(plan.structured_content.unwrap()["id"], "plan_2");
        // Unnamed items, text with a removal, and a removal of another layer
        // are refused before any request.
        for edits in [
            vec![PersonalRuleEditParam {
                layer: PersonalRuleLayerParam::ReadWhenNeeded { name: None },
                text: "When: x\n\ny\n".into(),
                remove: false,
            }],
            vec![edit("old", "text", true)],
            vec![PersonalRuleEditParam {
                layer: PersonalRuleLayerParam::Shared,
                text: String::new(),
                remove: true,
            }],
        ] {
            assert!(server
                .propose_personal_rules_impl(ProposePersonalRulesParams {
                    merge_pages: false,
                    rules_block: None,
                    base_version: None,
                    edits,
                })
                .await
                .is_err());
        }
        assert_eq!(mock.received_requests().await.unwrap().len(), 1);
    }

    #[test]
    fn credential_refusal_names_a_read_when_needed_rule_without_echoing_text() {
        let message =
            credential_message("personal_rule_credential: layer=read-when-needed:pr-proof line=3")
                .unwrap();
        assert!(message.contains("read-when-needed rule pr-proof on line 3"));
        assert!(credential_message(
            "personal_rule_credential: layer=read-when-needed:Bad Name line=3"
        )
        .is_none());
        assert!(
            credential_message("personal_rule_credential: layer=read-when-needed: line=3")
                .is_none()
        );
    }

    #[test]
    fn schemas_require_an_explicit_layer_and_tool_name() {
        let read = serde_json::to_value(schemars::schema_for!(ReadPersonalRulesParams)).unwrap();
        let edit = serde_json::to_value(schemars::schema_for!(PersonalRuleEditParam)).unwrap();
        assert_eq!(read["required"], serde_json::json!(["layer"]));
        assert!(read["properties"]["layer"].to_string().contains("shared"));
        assert!(read["properties"]["layer"].to_string().contains("tool"));
        assert!(edit["properties"]["layer"].to_string().contains("tool"));
        assert!(edit.to_string().contains("exact tool"));
        assert!(serde_json::from_value::<ReadPersonalRulesParams>(serde_json::json!({})).is_err());
        assert!(
            serde_json::from_value::<PersonalRuleEditParam>(serde_json::json!({
                "layer":{"kind":"tool"},"text":"rule"
            }))
            .is_err()
        );
    }

    /// The schema must allow what the description advertises: a bare string.
    #[test]
    fn the_layer_schema_allows_a_bare_string_as_well_as_the_object() {
        let read = serde_json::to_value(schemars::schema_for!(ReadPersonalRulesParams)).unwrap();
        let schema = serde_json::to_string(&read).unwrap();
        // Resolve the layer property (possibly through $ref) and look for both forms.
        let layer = &read["properties"]["layer"];
        let all = format!("{layer} {schema}");
        assert!(all.contains("anyOf"), "{all}");
        assert!(all.contains("\"type\":\"string\""), "no string form: {all}");
        assert!(all.contains("\"kind\""), "no tagged form: {all}");
        for value in ["shared", "claude-code"] {
            let parsed = serde_json::from_value::<ReadPersonalRulesParams>(
                serde_json::json!({"layer": value}),
            );
            assert!(parsed.is_ok(), "{value}");
        }
    }
}

/// The note listing what Wenlan changed by itself, with no Undo (an AI tool
/// cannot undo it); `None` when there is nothing to say.
pub(crate) fn applied_changes_text(
    changes: &wenlan_types::rulesync::AppliedChanges,
) -> Option<String> {
    use wenlan_types::rulesync::AppliedChangeKind;
    let done: Vec<_> = changes
        .changes
        .iter()
        .filter(|line| !line.waiting)
        .collect();
    if done.is_empty() {
        return None;
    }
    let mut out = String::from("Changes Wenlan made:");
    for line in done {
        let rules = if line.count == 1 { "rule" } else { "rules" };
        let what = if let Some(words) = line.from.weekly_line() {
            // The weekly pass is said in plain words, with no number.
            words.to_owned()
        } else {
            match line.kind {
                AppliedChangeKind::Added => {
                    format!("{} {rules} added from the person's pages", line.count)
                }
                AppliedChangeKind::TakenOut => {
                    format!(
                        "Wenlan stopped sending {} {rules} an AI wrote without the person's say-so",
                        line.count
                    )
                }
                AppliedChangeKind::Changed => format!(
                    "{} changed the person's rules",
                    line.by.as_deref().unwrap_or("An AI tool")
                ),
            }
        };
        out.push_str(&format!("\n- {what}"));
        for text in &line.texts {
            out.push_str(&format!("\n  - {}", text.trim()));
        }
        // The id sits only in the command, never in the sentence above.
        out.push_str(&format!(
            "\n  To undo, the person runs `wenlan rules review {} undo` in their own terminal.",
            line.id
        ));
    }
    Some(out)
}

#[cfg(test)]
mod applied_tests {
    use super::*;
    use wenlan_types::rulesync::{AppliedChangeKind, AppliedChangeLine, AppliedChanges};

    fn line(kind: AppliedChangeKind, texts: &[&str], waiting: bool) -> AppliedChangeLine {
        AppliedChangeLine {
            id: "c0ffee".into(),
            kind,
            by: None,
            from: Default::default(),
            count: texts.len(),
            at: 1,
            waiting,
            texts: texts.iter().map(|t| t.to_string()).collect(),
        }
    }

    /// UX-SKILL-51: `read_personal_rules` lists what Wenlan changed, with the
    /// next step, and says nothing when there is nothing.
    #[test]
    fn ux_skill_51_read_personal_rules_lists_changes_wenlan_made() {
        assert_eq!(applied_changes_text(&AppliedChanges::default()), None);
        let text = applied_changes_text(&AppliedChanges {
            changes: vec![
                line(AppliedChangeKind::Added, &["Check the build."], false),
                line(AppliedChangeKind::TakenOut, &["Say hi."], false),
                line(AppliedChangeKind::Added, &["Held back."], true),
            ],
            ..Default::default()
        })
        .unwrap();
        assert!(text.starts_with("Changes Wenlan made:"), "{text}");
        assert!(text.contains("1 rule added from the person's pages\n  - Check the build."));
        assert!(
            text.contains("Wenlan stopped sending 1 rule an AI wrote without the person's say-so")
        );
        assert!(!text.contains("Held back."), "{text}");
        assert!(
            text.contains("1 rule added from the person's pages\n  - Check the build.\n  To undo, the person runs `wenlan rules review c0ffee undo` in their own terminal.")
        );
        // The summary sentence carries no id.
        assert!(!text
            .lines()
            .any(|line| line.starts_with("- ") && line.contains("c0ffee")));
    }

    /// UX-SKILL-54: a change of the weekly pass is said in plain words, with
    /// no number, and still lists its rules and the way to undo it.
    #[test]
    fn ux_skill_54_weekly_changes_are_said_without_a_number() {
        for from in [
            wenlan_types::rulesync::AppliedChangeFrom::WeeklyPreferences,
            wenlan_types::rulesync::AppliedChangeFrom::WeeklyLessons,
        ] {
            let mut weekly = line(
                AppliedChangeKind::Added,
                &["Keep replies short.", "Use pnpm."],
                false,
            );
            weekly.from = from;
            let text = applied_changes_text(&AppliedChanges {
                changes: vec![weekly],
                ..Default::default()
            })
            .unwrap();
            let first = text.lines().nth(1).unwrap();
            assert!(!first.chars().any(|c| c.is_ascii_digit()), "{first}");
            assert!(first.contains("more than once"), "{first}");
            assert!(text.contains("  - Keep replies short."), "{text}");
            assert!(text.contains("wenlan rules review c0ffee undo"), "{text}");
        }
    }
}
