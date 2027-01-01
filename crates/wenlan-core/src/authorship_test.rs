// SPDX-License-Identifier: Apache-2.0
//! Pure tests for sentence authorship and the sentence write gate.

use super::*;
use wenlan_types::authorship::SentenceAuthor::{Ai, Original, Person, Unknown};

fn v<'a>(version: i64, edited_by: &'a str, content: &'a str) -> VersionText<'a> {
    VersionText {
        version,
        edited_by,
        content,
    }
}

fn authors(rows: &[SentenceAuthorship]) -> Vec<SentenceAuthor> {
    rows.iter().map(|r| r.author).collect()
}

fn derive(kind: &str, versions: &[VersionText<'_>]) -> Vec<SentenceAuthorship> {
    let none = HashMap::new();
    derive_authorship("p", kind, versions, &none, &none, &HashMap::new(), false)
}

#[test]
fn units_split_lines_then_sentences_and_ignore_markers_and_wrapping() {
    let body = "# Title\n\nFirst claim.[1] Second claim.\n\n- A list item\n---\n";
    let units = sentence_units(body);
    let texts: Vec<&str> = units.iter().map(|u| u.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "# Title",
            "First claim.[1]",
            "Second claim.",
            "- A list item"
        ]
    );
    assert_eq!(&body[units[1].start..units[1].end], "First claim.[1]");
    assert_eq!(units[1].norm, "First claim.");
    assert!(units[0].whole_line && !units[1].whole_line && units[3].whole_line);
    assert!(units[1].blank_before);
    assert_eq!(
        sentence_hash(&normalize_sentence("First   claim.[2]")),
        units[1].hash,
        "re-citing or re-spacing a sentence keeps its hash"
    );
}

fn texts(body: &str) -> Vec<String> {
    sentence_units(body).into_iter().map(|u| u.text).collect()
}

#[test]
fn chinese_sentences_split_on_their_own_punctuation() {
    assert_eq!(
        texts("週二的訪客比週一多。我們有一整天可以回留言。"),
        ["週二的訪客比週一多。", "我們有一整天可以回留言。"]
    );
    assert_eq!(
        texts("真的嗎？「好！」他說。[1]然後走了。"),
        ["真的嗎？", "「好！」", "他說。[1]", "然後走了。"]
    );
    assert_eq!(
        texts("混合 English. 中文句子。"),
        ["混合 English.", "中文句子。"]
    );
}

#[test]
fn an_abbreviation_does_not_end_the_sentence() {
    assert_eq!(
        texts("The sale starts on Tuesday at 12:01 a.m. Pacific. Doors open early."),
        [
            "The sale starts on Tuesday at 12:01 a.m. Pacific.",
            "Doors open early."
        ]
    );
    assert_eq!(
        texts("Ask Dr. Lee, e.g. about dosing. Then rest."),
        ["Ask Dr. Lee, e.g. about dosing.", "Then rest."]
    );
}

#[test]
fn a_person_touch_up_makes_the_sentence_theirs_but_keeps_its_ai_origin() {
    let rows = derive(
        "distilled",
        &[
            v(1, "create", "The launch is in March. The team is small."),
            v(
                2,
                "manual_edit",
                "The launch is in April. The team is small.",
            ),
        ],
    );
    assert_eq!(authors(&rows), [Person, Ai]);
    assert_eq!(
        rows[0].origin, Ai,
        "a touch-up keeps the citation requirement"
    );
    assert_eq!(rows[0].since_version, 2);
    assert_eq!(rows[1].since_version, 1);
    assert_eq!(rows[1].version, 2);
}

#[test]
fn a_new_sentence_from_the_person_has_person_origin_and_an_ai_rewrite_takes_it_back() {
    let rows = derive(
        "distilled",
        &[
            v(1, "create", "AI wrote this."),
            v(
                2,
                "manual_edit",
                "AI wrote this. Completely different words here.",
            ),
        ],
    );
    assert_eq!(authors(&rows), [Ai, Person]);
    assert_eq!(rows[1].origin, Person);

    let rows = derive(
        "distilled",
        &[
            v(1, "create", "Mine now."),
            v(2, "manual_edit", "Mine now, really."),
            v(3, "agent_refresh", "The agent rewrote it."),
        ],
    );
    assert_eq!(
        authors(&rows),
        [Ai],
        "a direct AI edit is recorded as AI-written"
    );
}

#[test]
fn migration_87_seed_is_unknown_and_protected_only_on_guarded_pages() {
    let rows = derive(
        "distilled",
        &[
            v(1, "migration_87", "Old text. More old text."),
            v(2, "distill", "Old text. A fresh AI line."),
        ],
    );
    assert_eq!(authors(&rows), [Unknown, Ai]);
    assert_eq!(rows[0].confidence, AuthorshipConfidence::Uncertain);
    assert!(is_protected(Unknown, true));
    assert!(!is_protected(Unknown, false));
    assert!(is_protected(Person, false));
    assert!(is_protected(Original, false));
    assert!(!is_protected(Ai, true));
}

#[test]
fn moved_and_rewrapped_sentences_keep_their_author() {
    let rows = derive(
        "authored",
        &[
            v(1, "create", "Person one.\nPerson two."),
            v(2, "distill", "Person two.\nAI added this.\nPerson   one."),
        ],
    );
    assert_eq!(authors(&rows), [Person, Ai, Person]);
}

#[test]
fn a_link_rewrite_keeps_the_author_of_the_sentence_it_touched() {
    let rows = derive(
        "authored",
        &[
            v(1, "create", "See [[Old name]] for details."),
            v(2, "link_rename", "See [[New name]] for details."),
        ],
    );
    assert_eq!(authors(&rows), [Person]);
}

#[test]
fn accepted_proposals_are_the_persons_with_ai_origin_and_unknown_writers_are_uncertain() {
    let accepted_text = "The AI suggested this.";
    let hash = sentence_hash(&normalize_sentence(accepted_text));
    let accepted = HashMap::from([(2, HashSet::from([hash]))]);
    let rows = derive_authorship(
        "p",
        "authored",
        &[
            v(1, "create", "Something else entirely here."),
            v(2, "manual_edit", accepted_text),
            v(3, "someone_new", "The AI suggested this. Mystery line."),
        ],
        &accepted,
        &HashMap::new(),
        &HashMap::new(),
        false,
    );
    assert_eq!(authors(&rows), [Person, Unknown]);
    assert!(rows[0].accepted);
    assert_eq!(rows[0].origin, Ai);
    assert_eq!(rows[1].confidence, AuthorshipConfidence::Uncertain);
}

#[test]
fn a_truncated_history_starts_from_unknown() {
    let rows = derive_authorship(
        "p",
        "distilled",
        &[
            v(40, "distill", "Old line."),
            v(41, "distill", "Old line. New line."),
        ],
        &HashMap::new(),
        &HashMap::new(),
        &HashMap::new(),
        true,
    );
    assert_eq!(authors(&rows), [Unknown, Ai]);
}

/// `versions`, where each pair of `back` is a version and the one it put back.
fn after_undo(versions: &[VersionText<'_>], back: &[(i64, i64)]) -> Vec<SentenceAuthor> {
    let none = HashMap::new();
    let back = back.iter().copied().collect();
    let kind = "authored";
    authors(&derive_authorship(
        "p", kind, versions, &none, &none, &back, false,
    ))
}

#[test]
fn restore_matches_each_copy_including_one_already_on_the_page() {
    let versions = [
        v(1, "create", "See the list.\nGo."),
        v(2, "manual_edit", "Go.\nSee the list.\nGo."),
        v(3, "manual_edit", "See the list.\nGo."),
        v(4, "manual_edit", "Go."),
        v(5, "person_asked", "Go.\nSee the list.\nGo."),
    ];
    let none = HashMap::new();
    let back = HashMap::from([(5, 2)]);
    let rows = derive_authorship("p", "distilled", &versions, &none, &none, &back, false);
    assert_eq!(authors(&rows), [Person, Ai, Ai]);
    // A card edited down to one of two adjacent copies cannot distinguish them.
    let versions = [
        v(1, "create", "Go."),
        v(2, "manual_edit", "Go.\nGo."),
        v(3, "distill", "Wait."),
        v(4, "person_asked", "Go."),
    ];
    let rows = derive_authorship(
        "p",
        "distilled",
        &versions,
        &none,
        &none,
        &HashMap::from([(4, 2)]),
        false,
    );
    assert_eq!(authors(&rows), [Person]);
}

#[test]
fn a_restore_leaves_a_persons_sentence_on_the_page_theirs() {
    // The person took the AI's line out and wrote the same words themself.
    let versions = [
        v(1, "agent_create", "See the list.\nGo."),
        v(2, "manual_edit", "See the list."),
        v(3, "manual_edit", "See the list.\nGo."),
        v(4, "distill", "Go."),
        v(5, "person_asked", "See the list.\nGo."),
    ];
    assert_eq!(after_undo(&versions, &[(5, 1)]), [Ai, Person]);
}

#[test]
fn ux_who_2_what_an_undo_brings_back_has_the_writer_it_had_there() {
    // The same words twice: each copy keeps its own writer.
    let twice = "Go.\nSee the list.\nGo.";
    let mut versions = vec![
        v(1, "create", "Go.\nSee the list."),
        v(2, "distill", twice),
        v(3, "manual_edit", "Go.\nSee the list.\nGo.\nWait."),
        v(4, "person_asked", twice),
    ];
    assert_eq!(after_undo(&versions, &[(4, 2)]), [Person, Person, Ai]);
    // Both gone, and both back.
    versions.push(v(5, "distill", "Something else entirely here."));
    versions.push(v(6, "person_asked", twice));
    let back = [(4, 2), (6, 2)];
    assert_eq!(after_undo(&versions, &back), [Person, Person, Ai]);
    // An undo of the undo, from a version that was one itself.
    versions.push(v(7, "person_asked", "Something else entirely here."));
    versions.push(v(8, "person_asked", twice));
    assert_eq!(after_undo(&versions[..7], &[(4, 2), (6, 2), (7, 5)]), [Ai]);
    let back = [(4, 2), (6, 2), (7, 5), (8, 6)];
    assert_eq!(after_undo(&versions, &back), [Person, Person, Ai]);

    // The person's words, which the AI wrote again later.
    let versions = [
        v(1, "create", "Go.\nSee the list."),
        v(2, "manual_edit", "See the list."),
        v(3, "distill", "Go.\nSee the list."),
        v(4, "distill", "See the list."),
        v(5, "manual_edit", "Go.\nSee the list."),
    ];
    assert_eq!(after_undo(&versions, &[(5, 1)]), [Person, Person]);
}

#[test]
fn imported_original_text_is_never_the_persons() {
    assert_eq!(
        version_author("create", "original"),
        VersionAuthor::Original
    );
    assert_eq!(
        version_author("chat_import", "distilled"),
        VersionAuthor::Original
    );
    assert_eq!(version_author("create", "authored"), VersionAuthor::Person);
    assert_eq!(
        version_author("migration_87", "authored"),
        VersionAuthor::Unknown
    );
}

#[test]
fn the_gate_keeps_a_rewritten_person_sentence_and_lands_the_ai_change() {
    let current = "Mine stays.[1] The AI line.[2]\n";
    let new = "Mine rewritten by AI.[1] The AI line, better.[2]\n";
    let protected = HashSet::from([0]);
    let plan = plan_sentence_gate(current, new, &protected).expect("a protected change");
    assert_eq!(plan.content, "Mine stays.[1] The AI line, better.[2]\n");
    assert_eq!(
        plan.proposals,
        [PlannedProposal {
            sentence_hash: sentence_hash("Mine stays."),
            before: "Mine stays.[1]".into(),
            after: "Mine rewritten by AI.".into(),
            reason: None,
        }]
    );
    assert_eq!(
        plan.markers,
        [MarkerOrigin::Current(1), MarkerOrigin::New(2)]
    );
}

#[test]
fn a_put_back_person_line_keeps_its_markers_in_body_order() {
    // The machine drops the person's cited line and rewrites around it.
    let current = "AI intro.[1]\nMy cited line.[2][3]\nAI outro.[4]\n";
    let new = "AI intro, new.[1]\nAI outro.[2]\n";
    let plan = plan_sentence_gate(current, new, &HashSet::from([1])).expect("a deletion");
    assert_eq!(
        plan.content,
        "AI intro, new.[1]\nMy cited line.[2][3]\nAI outro.[2]\n"
    );
    assert_eq!(
        plan.markers,
        [
            MarkerOrigin::New(1),
            MarkerOrigin::Current(2),
            MarkerOrigin::Current(3),
            MarkerOrigin::New(2),
        ]
    );
}

#[test]
fn the_gate_puts_back_a_deleted_person_line_and_passes_untouched_writes() {
    let current = "# Notes\n\nMy own line.\n\nAI paragraph.\n";
    let new = "# Notes\n\nAI paragraph, rewritten.\n";
    let protected = HashSet::from([0, 1]);
    let plan = plan_sentence_gate(current, new, &protected).expect("a deletion of mine");
    assert_eq!(
        plan.content,
        "# Notes\n\nMy own line.\n\nAI paragraph, rewritten.\n"
    );
    assert_eq!(plan.proposals.len(), 1);
    assert_eq!(plan.proposals[0].after, "");

    let untouched = "# Notes\n\nMy own line.\n\nAI paragraph, rewritten.\n";
    assert_eq!(plan_sentence_gate(current, untouched, &protected), None);
    assert_eq!(plan_sentence_gate(current, new, &HashSet::new()), None);
}

#[test]
fn the_gate_treats_a_moved_person_sentence_as_kept() {
    let current = "Mine.\nAI one.\n";
    let new = "AI one.\nMine.\n";
    assert_eq!(plan_sentence_gate(current, new, &HashSet::from([0])), None);
}

#[test]
fn ux_who_2_a_line_written_twice_is_kept_twice() {
    let current = "## Tea\n\n$10\n\n## Coffee\n\n$10\n";
    let mine = HashSet::from([0, 1, 2, 3]);
    let plan = plan_sentence_gate(current, "## Tea\n\n$10\n", &mine).expect("two lines gone");
    assert_eq!(plan.content, current);
    let kept: Vec<&str> = plan.proposals.iter().map(|p| p.before.as_str()).collect();
    assert_eq!(kept, ["## Coffee", "$10"]);

    // Both copies moved: nothing is lost.
    let moved = "## Coffee\n\n$10\n\n## Tea\n\n$10\n";
    assert_eq!(plan_sentence_gate(current, moved, &mine), None);
    // The second copy is the AI's own: it may take it away.
    let plan = plan_sentence_gate(current, "## Tea\n\n$10\n", &HashSet::from([0, 1]));
    assert_eq!(plan, None);
    // The copy that stays is the AI's own, so it does not stand for the person's.
    let plan = plan_sentence_gate(current, "## Tea\n\n$10\n", &HashSet::from([2, 3]));
    assert_eq!(plan.expect("two lines gone").content, current);
}

fn cite(occurrence: u32, locator: &str) -> wenlan_types::pages::PageCitation {
    serde_json::from_value(serde_json::json!({
        "occurrence": occurrence, "marker": occurrence, "source_kind": "memory",
        "locator": locator, "score": 1.0, "status": "verified"
    }))
    .unwrap()
}

#[test]
fn merged_citations_follow_the_landing_markers_from_both_bodies() {
    let current = [cite(1, "person-src")];
    let new_json = serde_json::to_string(&[cite(1, "ai-old"), cite(2, "ai-src")]).unwrap();
    let markers = [MarkerOrigin::Current(1), MarkerOrigin::New(2)];
    let merged: Vec<wenlan_types::pages::PageCitation> =
        serde_json::from_str(&merge_gate_citations(Some(&new_json), &current, &markers).unwrap())
            .unwrap();
    let pairs: Vec<(u32, &str)> = merged
        .iter()
        .map(|c| (c.occurrence, c.locator.as_str()))
        .collect();
    assert_eq!(pairs, [(1, "person-src"), (2, "ai-src")]);

    // No machine map: the person's records still land; nothing at all stays
    // never annotated. Unparseable machine JSON keeps the person's.
    let only_person = merge_gate_citations(None, &current, &markers).unwrap();
    assert!(only_person.contains("person-src"));
    assert_eq!(merge_gate_citations(None, &[], &markers), None);
    assert!(merge_gate_citations(Some("not json"), &current, &markers)
        .unwrap()
        .contains("person-src"));
}

#[test]
fn alignment_pairs_only_touch_ups_as_replacements() {
    let ops = align(
        &["a b c", "keep this one", "z"],
        &["a b c d", "keep this one", "z", "new"],
    );
    assert_eq!(
        ops,
        [
            AlignOp::Replace(0, 0),
            AlignOp::Equal(1, 1),
            AlignOp::Equal(2, 2),
            AlignOp::Insert(3)
        ]
    );
    let unrelated = align(&["alpha"], &["omega"]);
    assert_eq!(unrelated, [AlignOp::Delete(0), AlignOp::Insert(0)]);
}

#[test]
fn a_rewritten_sentence_counts_once() {
    let before = "The shop opens at 9 am. It closes at 5 pm on Mondays. \
                  Parking is free. Cards are accepted.";
    let after = "The shop opens at 9 am. It is closed on Mondays. \
                 Street parking costs two dollars. Only cash is taken.";
    assert_eq!(changed_sentence_count(before, after), 3);
    assert_eq!(changed_sentence_count(before, before), 0);
    assert_eq!(
        changed_sentence_count(before, &format!("{before} A new line.")),
        1
    );
    assert_eq!(
        changed_sentence_count(before, "The shop opens at 9 am. Parking is free."),
        2
    );
}

#[test]
fn sentence_changes_pair_a_rewrite_and_keep_the_old_text() {
    use wenlan_types::authorship::SentenceChangeKind::{Added, Changed, Removed};
    let hash = |text: &str| sentence_hash(&normalize_sentence(text));
    let before = "The shop opens at 9 am. It closes at 5 pm on Mondays. \
                  Parking is free. Cards are accepted.";
    let after = "The shop opens at 9 am. It is closed on Mondays. \
                 Street parking costs two dollars. Only cash is taken.";
    let changes = sentence_changes(before, after);
    let got: Vec<_> = changes
        .iter()
        .map(|c| (c.kind, c.hash.clone(), c.before.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (
                Changed,
                Some(hash("It is closed on Mondays.")),
                Some("It closes at 5 pm on Mondays.")
            ),
            (
                Changed,
                Some(hash("Street parking costs two dollars.")),
                Some("Parking is free.")
            ),
            (
                Changed,
                Some(hash("Only cash is taken.")),
                Some("Cards are accepted.")
            ),
        ]
    );
    assert!(sentence_changes(before, before).is_empty());

    let added = sentence_changes(before, &format!("{before} A new line."));
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].kind, Added);
    assert_eq!(added[0].hash, Some(hash("A new line.")));
    assert_eq!(added[0].before, None);

    let removed = sentence_changes(before, "The shop opens at 9 am. Parking is free.");
    let got: Vec<_> = removed
        .iter()
        .map(|c| (c.kind, c.hash.is_none(), c.before.as_deref()))
        .collect();
    assert_eq!(
        got,
        [
            (Removed, true, Some("It closes at 5 pm on Mondays.")),
            (Removed, true, Some("Cards are accepted.")),
        ]
    );
}

fn writer<'a>(source_id: &'a str, agent: Option<&'a str>) -> MemoryWriter<'a> {
    MemoryWriter {
        source_id,
        source_agent: agent,
        ..Default::default()
    }
}

/// A night may change only what an AI wrote. The rule reads the columns every
/// memory has, in the order the owner's data showed they can be trusted.
#[test]
fn a_memory_s_writer_comes_from_the_tool_that_saved_it() {
    assert_eq!(memory_author(writer("mem_1", Some("claude-code"))), Ai);
    assert_eq!(memory_author(writer("mem_2", Some("wenlan"))), Ai);
    assert_eq!(memory_author(writer("mem_3", Some("refinery"))), Ai);
    // Imports are the original text, never the AI's to rewrite.
    assert_eq!(memory_author(writer("obs_1", Some("obsidian"))), Original);
    assert_eq!(memory_author(writer("doc_1", Some(" Folder"))), Original);
    assert_eq!(
        memory_author(writer("import_chatgpt_abc_0", None)),
        Original
    );
    assert_eq!(
        memory_author(writer("import_batch_0_1", Some("chatgpt"))),
        Original
    );
    assert_eq!(
        memory_author(MemoryWriter {
            origin_class: Some("document_ingest"),
            ..writer("x", Some("claude-code"))
        }),
        Original
    );
    // Typed in the app wins over the tool that carried it.
    assert_eq!(
        memory_author(MemoryWriter {
            authored: true,
            ..writer("mem_4", Some("claude-code"))
        }),
        Person
    );
    // Nothing names a writer: protected, like the person's.
    assert_eq!(memory_author(writer("mem_5", None)), Unknown);
    assert_eq!(memory_author(writer("mem_6", Some("  "))), Unknown);
}

#[test]
fn ux_ask_8_what_counts_as_left_out() {
    let page = "# Billing\n\nInvoices go out monthly. The tax rate is 9 percent.\n\n\
                Refunds are made by hand.\n\n```mermaid\nA --> B\nB --> C\n```\n";
    let gone = |after: &str| left_out(page, after, &[]);
    assert!(gone(page).is_empty());
    // Touched up, moved, or with the diagram and the heading changed.
    assert!(gone(
        "Refunds are made by hand.\n\nInvoices now go out monthly. The tax rate is 11 percent.\n"
    )
    .is_empty());
    // Another one at its place does not make up for it, whatever words they
    // share.
    for (before, after) in [
        (
            "Refunds are made by hand.",
            "Exports are saved as CSV files.",
        ),
        (
            "Wenlan keeps every page on this computer.",
            "Wenlan can export a page as PDF.",
        ),
        ("CEO: Ana Silva", "CEO: Bo Chen"),
        ("We moved to Lisbon in 2026.", "The 2026 budget is open."),
        ("我們可以手動退款。", "我們可以匯出檔案。"),
    ] {
        assert_eq!(left_out(before, after, &[]), [before], "{after}");
    }
    // One touched up sentence stands for one old one, the closest.
    let twins = "Refunds in the EU take five days. Refunds in the US take five days.";
    let (eu, us) = (
        "Refunds in the EU take five days.",
        "Refunds in the US take five days.",
    );
    assert_eq!(
        left_out(twins, "Refunds in the US take four days.", &[]),
        [eu]
    );
    // Said twice, now once.
    let (once, twice) = (
        "Refunds take a week [1].",
        "Refunds take a week.\n\nRefunds take a week.",
    );
    assert_eq!(left_out(twice, once, &[]), ["Refunds take a week."]);
    assert!(left_out(once, twice, &[]).is_empty());
    // A code block that never closes hides nothing.
    assert_eq!(
        left_out(
            "```\nRefunds are made by hand.",
            "```\nExports go to a file.",
            &[]
        ),
        ["Refunds are made by hand."]
    );
    // A reason is for the sentence it names, and not for its twin.
    let both = [eu.to_string(), us.to_string()];
    let why = |gone: &[String], said: &[(&str, &'static str)]| reasons_for(gone, said, twins);
    let (first, second) = (Some("repeated"), Some("source_gone"));
    assert_eq!(why(&both, &[(us, "source_gone")]), [None, second]);
    assert_eq!(
        why(&both, &[(us, "source_gone"), (eu, "repeated")]),
        [first, second]
    );
    assert_eq!(why(&both[..1], &[(us, "repeated")]), [None]);
    // Copied with its list mark, an old source number or a slip, it is still
    // the one, and one entry covers both copies.
    assert_eq!(
        why(
            &both[..1],
            &[("- Refunds in the EU take five days [3].", "repeated")]
        ),
        std::slice::from_ref(&first)
    );
    assert_eq!(
        why(
            &both[..1],
            &[("Refunds in the EU take five days, always.", "repeated")]
        ),
        std::slice::from_ref(&first)
    );
    let copies = [eu.to_string(), eu.to_string()];
    assert_eq!(why(&copies, &[(eu, "repeated")]), [first, first]);
    // Merged, and one of the two explained: the other one is the one kept.
    assert_eq!(left_out(twins, "Refunds take five days.", &[eu]), [eu]);
    // One replaced and explained does not hide the loss of the other.
    assert_eq!(
        left_out(twins, "Refunds in the EU take four days.", &[eu]),
        ["Refunds in the US take five days."]
    );
    // The same in a list, whose marks and numbers are no words of a sentence.
    let list = "- Refunds in the EU take five days.\n- Refunds in the US take five days.";
    let item = ["- Refunds in the EU take five days.".to_string()];
    let given = |quote| reasons_for(&item, &[(quote, "repeated")], list);
    assert_eq!(given("- Refunds in the US take five days."), [None]);
    assert_eq!(given(eu), [Some("repeated")]);
    let steps = "1. Pack the box.\n2. Print a label.\n3. Refunds are made by hand.";
    assert_eq!(
        left_out(steps, "- Pack the box.\n- Print a label.", &[]),
        ["Refunds are made by hand."]
    );
    assert!(left_out(
        "> 3. Refunds are made by hand.",
        "Refunds are made by hand.",
        &[]
    )
    .is_empty());
}
