// SPDX-License-Identifier: Apache-2.0
use super::*;

fn said(speaker: ConversationSpeaker, text: &str) -> ConversationLine {
    ConversationLine {
        speaker,
        text: text.to_string(),
        at: Some(1),
    }
}

fn picked(messages: &[&str], kept: &[ConversationLine], memory: &str) -> Option<String> {
    let messages: Vec<String> = messages.iter().map(ToString::to_string).collect();
    pick(&messages, kept, None, memory)
}

#[test]
fn ux_ask_7_a_line_counts_only_when_it_stands_in_what_they_typed() {
    let you = said(ConversationSpeaker::You, "ship on  Friday");
    let ai = said(ConversationSpeaker::Ai, "ship on Friday");
    let memory = "Release day moved.";
    assert_eq!(
        picked(
            &["let's\nship on Friday, ok"],
            std::slice::from_ref(&you),
            memory
        )
        .as_deref(),
        Some("ship on Friday")
    );
    let long = format!("{} ship on Friday", "log ".repeat(600));
    for message in [
        "what is left?",
        "> ship on Friday",
        "```\nship on Friday\n```",
        "From: Ana\nship on Friday",
        "<pasted_content id=\"1\">ship on Friday</pasted_content>",
        &long,
    ] {
        assert_eq!(
            picked(&[message], std::slice::from_ref(&you), memory),
            None,
            "{message}"
        );
    }
    assert_eq!(picked(&["ship on Friday"], &[ai], memory), None);
}

#[test]
fn ux_ask_7_without_a_named_line_the_one_that_says_the_same_counts() {
    let memory = "Release ships on Friday";
    assert_eq!(
        picked(&["hello there", "ok release ships on Friday"], &[], memory).as_deref(),
        Some("ok release ships on Friday")
    );
    assert_eq!(picked(&["any news on the budget?"], &[], memory), None);
}

#[test]
fn ux_ask_7_a_conversation_a_program_ran_says_nothing_for_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let anchor = SaidAnchor {
        session_id: None,
        source_agent: None,
        saved_at: 1,
        text: "Release ships on Friday".into(),
        line: None,
        kept: Vec::new(),
    };
    for (origin, expected) in [
        ("codex_cli_rs", Some("ok release ships on Friday")),
        ("codex_exec", None),
    ] {
        let lines = [
            serde_json::json!({"type": "session_meta", "timestamp": "2026-12-29T01:00:00Z",
                "payload": {"id": "s", "originator": origin}}),
            serde_json::json!({"type": "event_msg", "timestamp": "2026-12-29T01:00:01Z",
                "payload": {"type": "user_message", "message": "ok release ships on Friday"}}),
        ];
        std::fs::write(&path, lines.map(|l| l.to_string()).join("\n")).unwrap();
        assert_eq!(
            typed_in("codex", &path, &anchor).as_deref(),
            expected,
            "{origin}"
        );
    }
    assert_eq!(typed_in("chatgpt", &path, &anchor), None);
}
