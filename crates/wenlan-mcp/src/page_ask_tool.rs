// SPDX-License-Identifier: Apache-2.0
//! The person's yes to a page change `write_page` left waiting, asked in
//! their AI tool's own question box (UX-CHAT-24). The box shows every change,
//! in one line that it wraps, or is not opened; only its "Yes" is relayed, for
//! exactly what it showed.

use rmcp::service::{Peer, RoleServer};
use wenlan_types::page_ask::{
    AiToolPageAbout, AiToolPageAnswerReply, AiToolPageAnswerRequest, AiToolPageChange,
    SENTENCE_SUGGESTIONS,
};
use wenlan_types::personal_rules::AiToolAnswerSource;
use wenlan_types::responses::{PageWriteOutcome, PageWriteResponse};

use super::rule_answer_tool::{ask_host, host_question, shows_whole};
use super::WenlanMcpServer;
use crate::client::{WenlanClient, WenlanError};
use crate::plan_answer::{HostAnswer, AI_TOOL_MARKER};

/// Some tools answer "no" by themselves without showing the question, so this
/// never says that the person was asked.
const LEFT_WAITING: &str = "No yes came from the person here, so nothing of theirs changed. Do not ask again or try another way. It waits on the page in Wenlan, where they can still accept it.";
const MOVED_ON: &str = "The person said yes, but the page or the waiting change moved on in Wenlan meanwhile, so nothing landed from here. Tell them, read_page again, and if the change is still missing make it on the current text.";
const NOT_LANDED: &str = "The person said yes, but Wenlan did not confirm the change. read_page to see whether it is there, and tell them.";

/// The whole question, or `None` when no box can show all of it.
fn question(ask: &AiToolPageChange) -> Option<String> {
    [false, true]
        .into_iter()
        .filter_map(|shorten| worded(ask, shorten))
        .find(|question| shows_whole(&host_question(question)))
}

/// `None` when the change would not read as what it is.
fn worded(ask: &AiToolPageChange, shorten: bool) -> Option<String> {
    let title = inner_quotes(&ask.title);
    let opens = match ask.about {
        AiToolPageAbout::Locked => format!("You locked “{title}”. "),
        AiToolPageAbout::YourSentences if ask.changes.len() == 1 => {
            format!("This sentence in “{title}” is yours. ")
        }
        AiToolPageAbout::YourSentences => format!("These sentences in “{title}” are yours. "),
        AiToolPageAbout::HoldsYourSentences => {
            format!("“{title}” has sentences of your own. ")
        }
        AiToolPageAbout::Page => format!("In “{title}”: "),
    };
    let mut asks: Vec<String> = Vec::new();
    for change in &ask.changes {
        asks.push(match (&change.now, &change.new) {
            (Some(now), Some(new)) => {
                // An "…" of its own would look like words left out here.
                if new.contains('…') && !now.contains('…') {
                    return None;
                }
                let (now, new) = if shorten {
                    around_the_change(now, new)
                } else {
                    (now.clone(), new.clone())
                };
                let (now, new) = (inner_quotes(&now), inner_quotes(&new));
                if now == new {
                    return None;
                }
                format!("change “{now}” to “{new}”")
            }
            (Some(now), None) => format!("take out “{}”", inner_quotes(now)),
            (None, new) => format!("add “{}”", inner_quotes(new.as_deref().unwrap_or_default())),
        });
    }
    if ask.sources_change {
        asks.push("change which sources are cited".into());
    }
    let mut asks = asks.join("; ");
    if let Some(first) = asks.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    Some(format!("{opens}{asks}?"))
}

/// A sentence's own quotes, as they read inside the question's.
fn inner_quotes(text: &str) -> String {
    text.replace('“', "‘").replace('”', "’")
}

/// Unchanged words kept on each side of what changes in a long sentence.
const WORDS_AROUND: usize = 3;

/// `text` in words with the space after each; Chinese and Japanese, which
/// have none, letter by letter.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    let mut starts = true;
    for letter in text.chars() {
        let alone = letter >= '\u{2e80}';
        match words.last_mut() {
            Some(word) if !starts && !alone => word.push(letter),
            _ => words.push(letter.to_string()),
        }
        starts = alone || letter == ' ';
    }
    words
}

/// Both sentences without the words far from what changes, marked by "…".
fn around_the_change(now: &str, new: &str) -> (String, String) {
    let (now, new) = (words(now), words(new));
    let least = now.len().min(new.len());
    let start = (0..least).take_while(|&i| now[i] == new[i]).count();
    let end = (1..=least - start)
        .take_while(|&i| now[now.len() - i] == new[new.len() - i])
        .count();
    let (skip, drop) = (
        start.saturating_sub(WORDS_AROUND),
        end.saturating_sub(WORDS_AROUND),
    );
    let cut = |words: &[String]| {
        let kept = words[skip..words.len() - drop].concat();
        let (before, after) = (
            if skip > 0 { "… " } else { "" },
            if drop > 0 { " …" } else { "" },
        );
        format!("{before}{}{after}", kept.trim_end())
    };
    (cut(&now), cut(&new))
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
        let answer = ask_host(peer, &question(&ask)?).await;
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
                    // The card tells the change, and Undo names it, by the
                    // version it made.
                    response.version = client
                        .get::<wenlan_types::responses::PageReadResponse>(&format!(
                            "/api/pages/{page_id}"
                        ))
                        .await
                        .ok()
                        .map(|read| read.page.page.version);
                }
                Some(done(reply.changed, total))
            }
            Err(WenlanError::Api {
                status: 404 | 409, ..
            }) => Some(MOVED_ON.into()),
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
    response.warnings.retain(|w| !w.contains("as proposal"));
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

#[cfg(test)]
mod tests {
    use super::*;
    use wenlan_types::page_ask::AiToolPageLine;

    /// The box shows about four rows and hides the rest, so a long sentence is
    /// shown around what changes, and what still does not fit is not asked.
    #[test]
    fn ux_chat_24_a_question_the_box_would_cut_is_shortened_or_not_asked() {
        let ask = |now: &str, new: &str| {
            question(&AiToolPageChange {
                id: "sentences".into(),
                title: "Plan".into(),
                about: AiToolPageAbout::YourSentences,
                changes: vec![AiToolPageLine {
                    now: Some(now.into()),
                    new: Some(new.into()),
                }],
                sources_change: true,
                token: "t".into(),
            })
        };
        let (before, after) = ("word ".repeat(40), " end".repeat(40));
        let long = |month: &str| format!("{before}launch in “{month}”{after}");
        assert_eq!(
            ask(&long("March"), &long("April")).as_deref(),
            Some(
                "This sentence in “Plan” is yours. Change “… word launch in ‘March’ end end \
                 end …” to “… word launch in ‘April’ end end end …”; change which sources are cited?"
            )
        );
        assert_eq!(ask(before.trim(), after.trim()), None);
        // Repeated words are not counted from both ends.
        assert_eq!(
            around_the_change("a a", "a a a"),
            ("a a".to_string(), "a a a".to_string())
        );
        // Chinese has no spaces to cut at.
        let long = |month: &str| format!("{}{month}上線{}。", "字".repeat(90), "尾".repeat(90));
        assert!(ask(&long("三月"), &long("四月"))
            .unwrap()
            .contains("Change “… 字字字三月上線 …” to “… 字字字四月上線 …”"));
        // These would not read as what they are.
        assert_eq!(ask("We pay Anna and stay.", "… and stay."), None);
        assert_eq!(ask("Say “a”.", "Say ‘a’."), None);
    }
}
