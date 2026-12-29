// SPDX-License-Identifier: Apache-2.0
use super::*;
use wenlan_types::pages::PageCitation;

const MEMORY: &str = "The export job runs every night at two and writes one archive per Space.";

const BODY: &str = "\
Exports keep a copy of the library outside the app.[1]

## Export job

The export job writes an archive.[2] It skips empty Spaces.[1]

```sh
# export job, every night

wenlan export --archive
```

1. Choose a folder for the export archive.

2. Start the job.

## Restore

A restore reads the newest file.[2]

## Open Questions

- Does the export job run every night at two?
";

fn record(occurrence: u32, marker: u32, locator: &str) -> PageCitation {
    serde_json::from_value(serde_json::json!({
        "occurrence": occurrence, "marker": marker, "source_kind": "memory",
        "locator": locator, "score": 0.9, "status": "verified",
    }))
    .unwrap()
}

fn page(content: &str) -> Page {
    let mut page: Page = serde_json::from_value(serde_json::json!({
        "id": "p", "title": "Exports", "summary": null, "content": content,
        "entity_id": null, "space": "work", "source_memory_ids": ["a", "b"],
        "version": 3, "status": "active",
        "created_at": "2026-11-01T08:00:00Z",
        "last_compiled": "2026-11-02T08:00:00Z",
        "last_modified": "2026-11-02T09:30:00Z",
        "sources_updated_count": 0, "user_edited": false,
    }))
    .unwrap();
    if content == BODY {
        page.citations = vec![
            record(1, 1, "a"),
            record(2, 2, "b"),
            record(3, 1, "a"),
            record(4, 2, "b"),
        ];
    }
    page
}

fn source() -> NumberedSource {
    NumberedSource {
        index: 1,
        source_kind: "memory".into(),
        locator: "new".into(),
        text: MEMORY.into(),
    }
}

fn grown(page: &Page, answer: &str) -> (String, Vec<PageCitation>) {
    match add_to_page(page, &source(), &format!("NEW\n{answer}")) {
        Addition::Adds { content, citations } => {
            let records = citations.map(|(json, _)| serde_json::from_str(&json).unwrap());
            (content, records.unwrap_or_default())
        }
        other => panic!("{answer}: {other:?}"),
    }
}

/// 2026-12-27, on a real library: an on-device model wrote four pages out
/// again to add one memory each, and lost sentences, headings and citations.
#[test]
fn ux_hand_12_a_new_memory_only_adds_text_and_every_citation_keeps_its_source() {
    let page = page(BODY);

    let (content, citations) = grown(
        &page,
        "The export job runs every night at two. It writes one archive per Space.",
    );

    let added =
        "\n\nThe export job runs every night at two [3]. It writes one archive per Space [3].";
    assert_eq!(content.replacen(added, "", 1), BODY);
    // After the list that follows the paragraph about it, not inside the code
    // block or the list.
    assert!(
        content.contains(&format!("It skips empty Spaces.[1]{added}\n\n```sh")),
        "{content}"
    );
    let cited: Vec<_> = citations
        .iter()
        .map(|c| (c.occurrence, c.marker, c.locator.as_str()))
        .collect();
    assert_eq!(
        cited,
        [
            (1, 1, "a"),
            (2, 2, "b"),
            (3, 1, "a"),
            (4, 3, "new"),
            (5, 3, "new"),
            (6, 2, "b"),
        ]
    );
}

#[test]
fn an_answer_that_writes_the_page_out_again_adds_only_what_is_new() {
    let page = page(BODY);
    let prose = BODY.split("```").next().unwrap();
    let answer = format!("{prose}The export job runs every night at two.");

    let (content, _) = grown(&page, &answer);

    assert_eq!(
        content.replacen("\n\nThe export job runs every night at two [3].", "", 1),
        BODY
    );
}

/// 2026-12-27, qwen3.5-9b on copies of real pages: told to answer NOTHING, it
/// wrote that the memory was nothing new onto the page, 8 times of 8.
#[test]
fn ux_hand_12_a_memory_with_nothing_new_or_off_the_subject_leaves_the_page() {
    let page = page(&BODY.replace("empty Spaces.[1]", "empty Spaces [1]."));
    for answer in [
        "SAME",
        "**OTHER**",
        "SAME: the page has it.",
        "OTHER\nThe export job runs every night at two.",
        "NEW\nIt skips empty Spaces.",
        "NEW\nThe new memory repeats that the export job writes one archive per Space.",
        "NEW\n新記憶重複了 export job 每晚兩點執行。",
    ] {
        assert!(
            matches!(add_to_page(&page, &source(), answer), Addition::Nothing),
            "{answer}"
        );
    }
    // A page may be about memories: then such words are not about the task.
    let about = NumberedSource {
        text: "New memories are saved in one second.".into(),
        ..source()
    };
    assert!(matches!(
        add_to_page(&page, &about, "NEW\nA new memory is saved in one second."),
        Addition::Adds { .. }
    ));
}

#[test]
fn the_verdict_is_read_however_the_model_writes_it() {
    for (answer, expected) in [
        ("NEW\nText.", Some((true, "Text."))),
        ("New: Text.", Some((true, "Text."))),
        ("**new**\n\nText.", Some((true, "Text."))),
        ("NEW：文字。", Some((true, "文字。"))),
        ("(NEW) - Text.", Some((true, "Text."))),
        ("NEW\n**Price:** $9.", Some((true, "**Price:** $9."))),
        (
            "NEW\n-5 °C is the limit.",
            Some((true, "-5 °C is the limit.")),
        ),
        (
            "NEW: -5 °C is the limit.",
            Some((true, "-5 °C is the limit.")),
        ),
        ("Same.", Some((false, ""))),
        ("New evidence shows it.", None),
        ("Same as before.", None),
    ] {
        assert_eq!(verdict(answer), expected, "{answer}");
    }
}

#[test]
fn an_answer_the_memory_does_not_back_or_that_is_cut_off_is_refused() {
    let page = page(BODY);
    for answer in [
        "",
        "<think>only thoughts</think>",
        "Bananas are yellow and grow in warm countries.",
        "The export job runs every night at two and then",
        "The export job runs every night at two. <!-- hidden -->",
        "The export job runs every night at two.\n```sh\nexport\n```",
        "| The export job runs every night at two. |",
        "Here is the text to add: The export job runs every night at two.",
        "The export job runs every night at two for [[Spaces.",
    ] {
        assert!(
            matches!(
                add_to_page(&page, &source(), &format!("NEW\n{answer}")),
                Addition::Refused(_)
            ),
            "{answer}"
        );
    }
    let no_verdict = "The export job runs every night at two.";
    assert!(matches!(
        add_to_page(&page, &source(), no_verdict),
        Addition::Refused(_)
    ));
}

#[test]
fn a_passage_never_splits_a_list_and_stays_above_the_open_questions() {
    let list = "Intro line.\n\n- The export job runs every night.\n\n- Other point.\n\n## Open questions\n\nWhen does the export job run every night?";
    let (content, _) = grown(&page(list), "The export job runs every night at two.");
    assert_eq!(
        content,
        list.replace(
            "- Other point.",
            "- Other point.\n\nThe export job runs every night at two [3]."
        )
    );
    assert_eq!(
        grown(&page(""), "The export job runs every night at two.").0,
        "The export job runs every night at two [3]."
    );
}

#[test]
fn a_passage_stays_out_of_code_properties_and_open_questions() {
    let night = "The export job runs every night at two";
    for (text, before) in [
        ("## Open Questions\n\nWhich one?", "## Open Questions"),
        (
            "Intro.\n## 未解問題\n\nWhy every night at two?",
            "\n## 未解問題",
        ),
        (
            "Intro.\n\n````md\n```\nThe export job runs every night\n```\n\nat two\n````",
            "\n\n````md",
        ),
    ] {
        let (content, _) = grown(&page(text), &format!("{night}."));
        let added = format!("{night} [3].");
        assert!(content.find(&added) < content.find(before), "{content}");
        assert_eq!(
            content.replace(&added, "").replace('\n', ""),
            text.replace('\n', "")
        );
    }
    let (content, _) = grown(&page("---\ntitle: export job\n---\n"), &format!("{night}."));
    assert_eq!(
        content,
        format!("---\ntitle: export job\n---\n\n{night} [3].\n")
    );
}

#[test]
fn a_sentence_the_memory_does_not_back_is_left_out() {
    let night = "The export job runs every night at two.";
    for answer in [
        format!("{night} Bananas are yellow."),
        format!("Text to add:\n\n{night}"),
        format!("{night} It is on. This is that."),
        format!("```text\n{night}\n```"),
        format!("`bananas` are yellow.\n{night}"),
    ] {
        let (content, _) = grown(&page("Intro."), &answer);
        assert_eq!(
            content, "Intro.\n\nThe export job runs every night at two [3].",
            "{answer}"
        );
    }
}

#[test]
fn ux_hand_12_a_number_the_memory_does_not_say_is_not_added() {
    let memory = NumberedSource {
        text: "The trial lasts 30 days, costs $1,000 and starts 2026-12-08 for three teams. \
               One person has forty minutes and .5 GB until Jan 9. \
               Decision made."
            .into(),
        ..source()
    };
    let adds = |answer: &str| {
        let answer = format!("NEW\n{answer}");
        match add_to_page(&page("The trial is new."), &memory, &answer) {
            Addition::Adds { content, .. } => content.contains("trial lasts"),
            _ => false,
        }
    };
    for right in [
        "The trial lasts 30 days.",
        "The trial lasts 30 days and costs 1000 dollars.",
        "The trial lasts from December 8, 2026 for 3 teams.",
        "The trial lasts 30.0 days.",
        "1. The trial lasts 30 days.",
        "The trial lasts thirty days, with 40 minutes and 0.5 GB for 1 person.",
        "The trial lasts until 01-09.",
    ] {
        assert!(adds(right), "{right}");
    }
    for wrong in [
        "The trial lasts 90 days.",
        "The trial lasts ninety days.",
        "The trial lasts 5 days for 3 teams on December 30.",
        "The trial lasts 3 days for four teams.",
        "The trial lasts 30 days and costs $100.",
    ] {
        assert!(!adds(wrong), "{wrong}");
    }
}

#[test]
fn a_number_the_text_uses_for_something_else_is_never_given_to_the_new_memory() {
    // This [3] stood for a source that is gone.
    assert_eq!(marker_for(&page("Old text.[3] From [2024]."), "new"), 4);
    assert_eq!(marker_for(&page("Old text.[1]"), "new"), 3);
    // Already a source of the page: its own number.
    assert_eq!(marker_for(&page(BODY), "b"), 2);
}

/// Saving only the new record would make the page lose its source links.
#[test]
fn a_page_with_no_records_or_wrong_ones_gets_them_all_worked_out_again() {
    let mut one_missing = page(BODY);
    one_missing.citations.pop();
    for page in [one_missing, page("No source numbers yet.")] {
        let answer = "NEW\nThe export job runs every night at two.";
        assert!(matches!(
            add_to_page(&page, &source(), answer),
            Addition::Adds {
                citations: None,
                ..
            }
        ));
    }
}
