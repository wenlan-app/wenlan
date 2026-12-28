// SPDX-License-Identifier: Apache-2.0
//! The person's yes to a page change `write_page` left waiting, asked in
//! their AI tool's own question box (UX-CHAT-24). The box shows every change;
//! only its "Yes" is relayed, for exactly what it showed.

use rmcp::service::{Peer, RoleServer};
use wenlan_types::page_ask::{
    AiToolPageAbout, AiToolPageAnswerReply, AiToolPageAnswerRequest, AiToolPageChange,
    SENTENCE_SUGGESTIONS,
};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::responses::{PageWriteOutcome, PageWriteResponse};

use super::rule_answer_tool::{ask_form, is_codex, ONLY_YOU};
use super::WenlanMcpServer;
use crate::client::{WenlanClient, WenlanError};
use crate::plan_answer::{HostAnswer, AI_TOOL_MARKER};

const LEFT_WAITING: &str = "The person was asked here and left it waiting, so nothing of theirs changed. Do not ask again or try another way. They can still accept it on the page in Wenlan.";
const ANSWERED: &str = "The person said yes, but the change no longer waited: it was answered or replaced in Wenlan meanwhile. read_page to see how the page reads now, and tell them.";
const CHANGED: &str = "The person said yes, but the page changed meanwhile, so the change did not land. Tell them, read_page again and make the change on the current text.";
const NOT_LANDED: &str = "The person said yes, but Wenlan did not confirm the change. read_page to see whether it is there, and tell them.";

fn question(ask: &AiToolPageChange) -> String {
    let one = ask.changes.len() == 1;
    let title = &ask.title;
    match ask.about {
        AiToolPageAbout::Locked => format!("You locked “{title}”. Change it?"),
        AiToolPageAbout::YourSentences if one => {
            format!("This sentence in “{title}” is yours. Change it?")
        }
        AiToolPageAbout::YourSentences => {
            format!("These sentences in “{title}” are yours. Change them?")
        }
        AiToolPageAbout::HoldsYourSentences => {
            format!("“{title}” has sentences of your own. Change it?")
        }
        AiToolPageAbout::Page => format!("Change “{title}”?"),
    }
}

fn shown_changes(ask: &AiToolPageChange) -> String {
    let total = ask.changes.len();
    let blocks = ask.changes.iter().enumerate().map(|(at, change)| {
        let lines = match (&change.now, &change.new) {
            (Some(now), Some(new)) => format!("Now: “{now}”\nNew: “{new}”"),
            (Some(now), None) => format!("Take out: “{now}”"),
            (None, new) => format!("Add: “{}”", new.as_deref().unwrap_or_default()),
        };
        if total == 1 {
            lines
        } else {
            format!("Change {} of {total}\n{lines}", at + 1)
        }
    });
    let mut blocks: Vec<String> = blocks.collect();
    if ask.sources_change {
        blocks.push("It also changes which sources other sentences name.".into());
    }
    blocks.join("\n\n")
}

/// What the AI tool tells the person once their yes landed.
fn done(changed: usize, total: usize) -> String {
    let what = match (changed, total) {
        (1, 1) => "The change is on the page.".to_string(),
        (2, 2) => "Both changes are on the page.".to_string(),
        (all, total) if all == total => format!("All {total} changes are on the page."),
        (some, total) => format!("{some} of {total} changes are on the page; it changed meanwhile, so the rest still wait there."),
    };
    format!("The person said yes here. Tell them: Done. {what} The old version is in the page's history.")
}

impl WenlanMcpServer {
    /// Ask about what this write left waiting for the person, and bring
    /// `response` up to date with their answer. Returns what to tell the AI
    /// tool, or `None` when nobody was asked: nothing waits, this AI tool has
    /// no question box, the box cannot show all of the change, or nobody
    /// answered it.
    pub(super) async fn ask_about_page_change(
        &self,
        peer: &Peer<RoleServer>,
        client: &WenlanClient,
        page_id: &str,
        response: &mut PageWriteResponse,
    ) -> Option<String> {
        let id = match &response.revision_card_id {
            Some(card) => card.as_str(),
            // The second: this write asks for what already waits.
            None if !response.sentence_proposals.is_empty()
                || (response.edits_not_applied.iter()).any(|edit| edit.proposal_id.is_some()) =>
            {
                SENTENCE_SUGGESTIONS
            }
            None => return None,
        };
        if !self.host_prompt_reaches_the_person(peer) {
            return None;
        }
        let ask = client
            .get_with_header::<Vec<AiToolPageChange>>(
                &format!("/api/pages/{page_id}/ai-tool/waiting"),
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await
            .ok()?
            .into_iter()
            .find(|ask| ask.id == id)?;
        let (question, changes) = (question(&ask), shown_changes(&ask));
        // Codex puts the message above its scrolling form, so what may be long
        // goes in the form.
        let answer = if is_codex(peer) {
            let review = Some(("Changes".to_string(), changes));
            ask_form(peer, format!("{question} {ONLY_YOU}"), review, true).await
        } else {
            let message = format!("{question}\n\n{changes}\n\n{ONLY_YOU}");
            ask_form(peer, message, None, true).await
        };
        match answer {
            Some(HostAnswer::Accept) => {}
            Some(_) => return Some(LEFT_WAITING.into()),
            // The box failed or nobody came: as if there were none.
            None => return None,
        }
        let total = ask.changes.len();
        let request = AiToolPageAnswerRequest {
            id: ask.id,
            token: ask.token,
            source: AiToolAnswerSource::HostPrompt,
        };
        let landed = client
            .post_with_header::<_, AiToolPageAnswerReply>(
                &format!("/api/pages/{page_id}/ai-tool/answer"),
                &request,
                AI_TOOL_MARKER.0,
                AI_TOOL_MARKER.1,
            )
            .await;
        match landed {
            Ok(reply) => {
                if reply.changed == total {
                    now_on_the_page(response);
                }
                Some(done(reply.changed, total))
            }
            Err(WenlanError::Api { status: 404, .. }) => Some(ANSWERED.into()),
            Err(WenlanError::Api { status: 409, .. }) => Some(CHANGED.into()),
            Err(_) => Some(NOT_LANDED.into()),
        }
    }
}

/// The reply without what it said still waits.
fn now_on_the_page(response: &mut PageWriteResponse) {
    if response.gated {
        // They say why the page was left as it was.
        response.warnings.clear();
    }
    response
        .warnings
        .retain(|w| !w.contains("waits as proposal"));
    response
        .edits_not_applied
        .retain(|edit| edit.proposal_id.is_none());
    response.next_step = if response.edits_not_applied.is_empty() {
        String::new()
    } else {
        "The changes left in edits_not_applied were dropped, not made. Tell the person.".into()
    };
    response.gated = false;
    response.revision_card_id = None;
    response.write_outcome = Some(PageWriteOutcome::Wrote);
    response.version = None;
    response.sentence_proposals.clear();
}
