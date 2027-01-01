// SPDX-License-Identifier: Apache-2.0
use super::*;

fn anchor(memory: &str, quote: Option<(ConversationSpeaker, &str)>) -> SaidAnchor {
    SaidAnchor {
        session_id: None,
        source_agent: None,
        saved_at: 1,
        text: memory.into(),
        line: None,
        kept: quote
            .into_iter()
            .map(|(speaker, text)| ConversationLine {
                speaker,
                text: text.into(),
                at: Some(1),
            })
            .collect(),
    }
}

fn picked(messages: &[&str], anchor: &SaidAnchor) -> Option<String> {
    let messages: Vec<(i64, String)> = messages.iter().map(|m| (5, m.to_string())).collect();
    pick(&messages, anchor).map(|line| line.text)
}

#[test]
fn ux_ask_7_a_line_counts_only_when_it_stands_in_what_they_typed() {
    let named = anchor(
        "Release day moved.",
        Some((ConversationSpeaker::You, "ship on  Friday")),
    );
    for whole in ["don't ship on Friday", "should we ship on Friday?"] {
        assert_eq!(
            picked(&["hi", &format!("ok\n{whole}")], &named).as_deref(),
            Some(whole),
            "the whole line, not the part the AI named"
        );
    }
    let long = format!("Do not ship on Friday. {}", "More about it. ".repeat(60));
    assert_eq!(
        picked(&[&long], &named).as_deref(),
        Some("Do not ship on Friday.")
    );
    for message in [
        "what is left?",
        "> ship on Friday",
        "```\nship on Friday\n```",
        "From: Ana\nship on Friday",
        "<pasted_content id=\"1\">ship on Friday</pasted_content>",
        "ship on Friday, api_key=sk-abcdefghijklmnopqrstuvwx1234",
    ] {
        assert_eq!(picked(&[message], &named), None, "{message}");
    }
    let ai = anchor(
        "Release day moved.",
        Some((ConversationSpeaker::Ai, "ship on Friday")),
    );
    assert_eq!(picked(&["ship on Friday"], &ai), None);
}

#[test]
fn ux_ask_7_a_line_typed_after_the_save_is_not_where_it_came_from() {
    let named = anchor(
        "Release ships on Friday.",
        Some((ConversationSpeaker::You, "ship on Friday")),
    );
    let messages = [
        (1, "let's ship on Friday".to_string()),
        (
            900,
            "I know we said ship on Friday, but Thursday is right".to_string(),
        ),
    ];
    let line = pick(&messages, &named).unwrap();
    assert_eq!((line.text.as_str(), line.at), ("let's ship on Friday", 1));
    assert_eq!(pick(&messages[1..], &named), None);
}

#[test]
fn ux_ask_7_what_an_editor_put_before_the_request_was_not_typed() {
    let named = anchor("Release ships on Friday.", None);
    let open = "# Context from my IDE setup:\nship release ships on Friday";
    assert_eq!(picked(&[open], &named), None);
    let asked = format!("{open}\n\n## My request for Codex:\nwhat is this?");
    assert_eq!(picked(&[&asked], &named), None);
    let typed =
        "# Context from my IDE setup:\nx\n## My request for Codex:\nrelease ships on Friday";
    assert_eq!(
        picked(&[typed], &named).as_deref(),
        Some("release ships on Friday")
    );
}

#[test]
fn ux_ask_7_without_a_named_line_the_one_that_says_the_same_counts() {
    let memory = anchor("Release ships on Friday", None);
    assert_eq!(
        picked(&["hello there", "ok release ships on Friday"], &memory).as_deref(),
        Some("ok release ships on Friday")
    );
    assert_eq!(picked(&["any news on the budget?"], &memory), None);
}

#[test]
fn ux_ask_7_the_words_that_decide_are_whole_and_new() {
    let (before, after) = ("Shipping: ship Monday.", "We ship on Friday.");
    assert!(decides(
        "let's ship on Friday!",
        "ship on friday",
        before,
        after
    ));
    for (line, words) in [
        ("I know Fridays", "Friday"),
        ("put this on the list", "on"),
        ("yes, ship", "yes"),
        ("yes, ship", "ship"),
        ("let's ship on Friday", ""),
        ("let's ship on Friday", "on Friday then"),
    ] {
        assert!(!decides(line, words, before, after), "{line}: {words}");
    }
    assert!(decides("make it 5 days", "5 days", "3 days.", "5 days."));
    assert!(decides(
        "先只做英文版就好",
        "只做英文版",
        "網站會有中文和英文。",
        "網站先只做英文版。"
    ));
}

/// One word of theirs does not make the rest of a change theirs.
#[test]
fn ux_ask_7_everything_new_in_a_change_is_what_they_typed() {
    for (line, words, before, after, theirs) in [
        (
            "Move launch to April",
            "April",
            "Launch is in March.",
            "Launch is in April.",
            true,
        ),
        (
            "Move launch to April",
            "April",
            "Launch is in March.",
            "Launch is in April in Berlin.",
            false,
        ),
        (
            "we go with plan B",
            "plan B",
            "We go with plan A.",
            "We go with plan C, plan B later.",
            false,
        ),
        (
            "make it 5 days",
            "5 days",
            "It takes 3 days.",
            "It takes 5 days and costs $9.",
            false,
        ),
        ("發布改到四月", "四月", "三月發布。", "四月發布。", true),
        (
            "發布改到四月",
            "四月",
            "三月發布。",
            "四月在柏林發布。",
            false,
        ),
        (
            "四月去上海和南京。",
            "四月",
            "三月去東京。",
            "四月去海南。",
            false,
        ),
        (
            "四月去上海和南京。",
            "四月",
            "三月去東京。",
            "四月去東京。",
            true,
        ),
        ("改去北海。", "北海", "三月去北京。", "三月去北海。", true),
        (
            "改到四月。",
            "四月",
            "三月費用是10元5角。",
            "四月費用是105元。",
            false,
        ),
        (
            "Move the fee to April",
            "April",
            "The March fee is $10.",
            "The April fee is $10.10.",
            false,
        ),
        (
            "Move the fee to April",
            "April",
            "The March fee is $10.",
            "The April fee is €10.",
            false,
        ),
    ] {
        assert_eq!(decides(line, words, before, after), theirs, "{after}");
    }
}

#[test]
fn ux_ask_7_a_conversation_someone_else_ran_says_nothing_for_the_person() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("rollout.jsonl");
    let long = "ship on Friday ".repeat(300);
    for (origin, source, message, expected) in [
        (
            "codex_cli_rs",
            "cli",
            "ship on Friday",
            Some("ship on Friday"),
        ),
        ("codex_exec", "cli", "ship on Friday", None),
        ("codex_cli_rs", "mcp", "ship on Friday", None),
        // Codex's own reviewer quotes the whole chat as if the person typed it.
        ("codex-tui", "subagent", "ship on Friday", None),
        // Longer than the readers keep for naming the conversation.
        ("codex_cli_rs", "cli", &long, None),
    ] {
        let from = match source {
            "subagent" => serde_json::json!({"subagent": {"other": "guardian"}}),
            source => source.into(),
        };
        let lines = [
            serde_json::json!({"type": "session_meta", "timestamp": "2026-12-29T01:00:00Z",
                "payload": {"id": "s", "originator": origin, "source": from}}),
            serde_json::json!({"type": "event_msg", "timestamp": "2026-12-29T01:00:01Z",
                "payload": {"type": "user_message", "message": message}}),
        ];
        // As Codex 0.180 writes it, seen on 2026-12-30.
        let mut newer = lines.clone();
        newer[1]["payload"] = serde_json::json!({"type": "item_completed", "item": {
            "type": "UserMessage", "content": [{"type": "local_image", "path": "/w/dot.png"},
                {"type": "text", "text": message, "text_elements": []}]}});
        for lines in [lines, newer] {
            std::fs::write(&path, lines.map(|l| l.to_string()).join("\n")).unwrap();
            let line = typed_messages("codex", &path).and_then(|typed| {
                let mut from = anchor("ship on Friday", None);
                from.saved_at = i64::MAX / 2;
                pick(&typed, &from)
            });
            assert_eq!(
                line.map(|l| l.text).as_deref(),
                expected,
                "{origin} {source}"
            );
        }
    }
    assert_eq!(typed_messages("chatgpt", &path), None);
}

#[test]
fn ux_ask_7_only_the_tools_own_file_of_that_conversation_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let roots = TranscriptRoots {
        claude_dir: Some(dir.path().join("claude")),
        codex_dir: Some(dir.path().join("codex")),
    };
    for (tool, id, file, expected) in [
        (
            "codex",
            "s1",
            "codex/sessions/2026/rollout-9-s1.jsonl",
            true,
        ),
        ("claude-code", "s1", "claude/projects/w/s1.jsonl", true),
        ("claude-code", "s1", "claude/projects/w/s2.jsonl", false),
        (
            "claude-code",
            "s1",
            "repo/.claude/projects/w/s1.jsonl",
            false,
        ),
        ("codex", "s1", "claude/projects/w/s1.jsonl", false),
        (
            "chatgpt",
            "s1",
            "codex/sessions/2026/rollout-9-s1.jsonl",
            false,
        ),
    ] {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, "").unwrap();
        assert_eq!(
            kept_by_the_tool(tool, id, &path, &roots),
            expected,
            "{tool} {file}"
        );
    }
}
