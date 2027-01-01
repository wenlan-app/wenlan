// SPDX-License-Identifier: Apache-2.0

use super::super::tests::{
    fixture_rule_renderer, fixture_skill_renderer, Fixture, CLAUDE, CODEX, SHARED_RULES,
};
use super::*;
use wenlan_types::personal_rules::{PersonalRuleEdit, PersonalRuleLayer};

mod applied;
mod carry;
mod library;
mod real_shapes;
mod stuck_tool;

const CLAUDE_RULES: &str = "claudecode";

#[test]
fn personal_rule_proposer_uses_the_session_tool_when_no_agent_name_is_sent() {
    let mut headers = HeaderMap::new();
    headers.insert(
        wenlan_types::SESSION_HEADER,
        "codex:synthetic".parse().unwrap(),
    );
    assert_eq!(proposer(&headers).unwrap().as_deref(), Some("codex"));
}

#[tokio::test]
async fn personal_rule_apply_rejects_named_and_session_ai_callers() {
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE};

    let fixture = adopted_fixture();
    let before = std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap();
    let state = std::sync::Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    ));
    let mut person = HeaderMap::new();
    person.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
    assert!(require_local_person(&person).is_ok());
    let without_person = super::apply(
        State(state.clone()),
        HeaderMap::new(),
        Json(PersonalRuleApplyRequest {
            plan_id: "fixture".into(),
            with_also: false,
            expected_plan: None,
        }),
    )
    .await;
    assert!(without_person.is_err());
    for (header, value) in [
        ("x-agent-name", "codex"),
        (wenlan_types::SESSION_HEADER, "codex:fixture"),
    ] {
        let mut headers = person.clone();
        headers.insert(header, value.parse().unwrap());
        let result = super::apply(
            State(state.clone()),
            headers,
            Json(PersonalRuleApplyRequest {
                plan_id: "fixture".into(),
                // Apply with the steps passes the same person gate.
                with_also: true,
                expected_plan: None,
            }),
        )
        .await;
        let error = result.unwrap_err().to_string();
        assert!(
            error.contains("only the person using the daemon"),
            "{error}"
        );
    }
    assert_eq!(
        std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap(),
        before
    );
}

/// Each shared rule line, without blank lines, and who the record says set it.
fn shared_set_by(manifest: &Manifest) -> Vec<(String, Option<String>)> {
    let text = &manifest.master.shared;
    let origins = origin_lines(manifest, &PersonalRuleLayer::Shared, text).unwrap();
    text.lines()
        .zip(origins)
        .filter(|(line, _)| !line.trim().is_empty())
        .map(|(line, origin)| (line.to_owned(), origin.and_then(|origin| origin.proposer)))
        .collect()
}

fn set_by(manifest: &Manifest, layer: &PersonalRuleLayer, wanted: &str) -> Option<String> {
    let text = match layer {
        PersonalRuleLayer::Tool { tool } => &manifest.master.overlays[tool],
        _ => &manifest.master.shared,
    };
    let origins = origin_lines(manifest, layer, text).unwrap();
    let (_, origin) = text
        .lines()
        .zip(origins)
        .find(|(line, _)| *line == wanted)?;
    origin?.proposer
}

fn adopted_fixture() -> Fixture {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    fixture
}

fn page_rule(text: &str, id: &str, line: usize) -> PageRule {
    PageRule {
        text: text.into(),
        source_text: text.into(),
        location: wenlan_types::personal_rules::PageRuleLocation {
            page_id: Some(id.into()),
            line,
        },
        rule_id: format!("{id}:{line}"),
        author: None,
        proposer: None,
        person_made: false,
        source_page_id: format!("source-{id}"),
        source_quote: text.into(),
    }
}

fn preference_rule(text: &str, memory: &str, line: usize) -> PageRule {
    PageRule {
        text: text.into(),
        source_text: text.into(),
        location: wenlan_types::personal_rules::PageRuleLocation {
            page_id: None,
            line,
        },
        rule_id: format!("preference:{memory}"),
        author: None,
        proposer: None,
        person_made: true,
        source_page_id: String::new(),
        source_quote: String::new(),
    }
}

fn preview_page_move(
    fixture: &Fixture,
    snapshot: PageRuleSnapshot,
    generated: &[String],
) -> PersonalRulePlan {
    let manifest = fixture
        .setup
        .load_if_present()
        .unwrap()
        .unwrap_or_else(empty_manifest);
    let pages = PagePlan::Merge(snapshot);
    let prepared = fixture
        .setup
        .prepare_page_plan(
            &manifest,
            &pages,
            &crate::skill_grow::ToolFileLines::from_lines(generated.to_vec()),
            Some(PAGES_PROPOSER.into()),
            &fixture_rule_renderer,
        )
        .unwrap();
    remember_plan(
        &fixture.setup,
        prepared,
        Vec::new(),
        None,
        Some(pages),
        false,
    )
    .unwrap()
}

#[test]
fn personal_rules_page_merge_preserves_origins_and_round_trips_through_two_tool_files() {
    use super::super::tests::{CLAUDE, CODEX};

    let fixture = adopted_fixture();
    let generated = [
        "One rule.".into(),
        "Check the original receipt.".into(),
        "Keep meeting notes short.".into(),
    ];
    fixture.sync_generated(&generated);
    // The third line is a confirmed preference. It moves too, under its own
    // heading, and a preference saying the same as a page rule is kept once.
    let snapshot = PageRuleSnapshot {
        rules: vec![
            page_rule(&generated[0], "rule-page", 4),
            page_rule(&generated[1], "rule-page", 7),
            preference_rule(&generated[2], "mem_notes", 1),
            preference_rule(&generated[1], "mem_receipt", 2),
        ],
        revisions: BTreeMap::from([("rule-page".into(), 3)]),
        ..Default::default()
    };
    let old = std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap();
    let old_tool = std::fs::read(fixture.setup.home.join(CODEX)).unwrap();
    let plan = preview_page_move(&fixture, snapshot.clone(), &generated);
    assert_eq!(plan.page_merge.as_ref().unwrap().rule_count, 3);
    assert!(plan
        .changes
        .iter()
        .any(|change| change.after.contains(&generated[2])));
    assert_eq!(
        std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap(),
        old
    );
    assert_eq!(
        std::fs::read(fixture.setup.home.join(CODEX)).unwrap(),
        old_tool
    );
    let version = fixture
        .setup
        .apply_plan(
            &plan.id,
            None,
            &crate::skill_grow::tfl(&generated),
            Some(snapshot),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(version.summary.cause, MERGE_CAUSE);
    assert_eq!(version.summary.proposer.as_deref(), Some(PAGES_PROPOSER));
    assert_eq!(version.summary.confirmer.as_deref(), Some("person"));
    assert_eq!(version.summary.author, None);
    // The person's own yes in Wenlan records no other place.
    assert_eq!(version.summary.answered_via, None);
    let shared = &version.rules[0];
    let shared_line = |text| {
        shared
            .text
            .lines()
            .zip(&shared.origins)
            .find(|(line, _)| *line == text)
            .unwrap()
            .1
            .as_ref()
            .unwrap()
    };
    let duplicate = shared_line("One rule.");
    assert!(duplicate.kept_shared);
    assert_eq!(
        duplicate.pages[0].location.page_id.as_deref(),
        Some("rule-page")
    );
    assert_eq!(duplicate.pages[0].location.line, 4);
    assert_eq!(duplicate.pages[0].author, None);
    // Page rules join the opening section with no heading of their own.
    assert!(shared.text.contains("- Check the original receipt."));
    assert!(!shared.text.contains("How I work"));
    assert!(shared
        .text
        .contains("## What you told your tools\n\n- Keep meeting notes short."));
    assert_eq!(shared.text.matches(generated[1].as_str()).count(), 1);
    let preference = shared_line("- Keep meeting notes short.");
    assert_eq!(preference.pages[0].rule_id, "preference:mem_notes");
    assert_eq!(preference.pages[0].location.page_id, None);
    let receipt = shared_line("- Check the original receipt.");
    assert!(receipt
        .pages
        .iter()
        .any(|page| page.rule_id == "preference:mem_receipt"));
    let archive_path = fixture
        .setup
        .data
        .join(archive_path(&version.summary.id).unwrap());
    let archive = std::fs::read(&archive_path).unwrap();
    let pages: BTreeMap<String, Vec<String>> = serde_json::from_slice(&archive).unwrap();
    assert_eq!(pages["rule-page"], generated[..2]);
    assert_eq!(pages.len(), 1);

    // Passing the original generated data through the writer again models a
    // stale background read: nothing is generated after the move, so every
    // line reaches each tool once, from shared rules.
    assert!(fixture.sync_generated(&generated).blocked.is_empty());
    assert!(fixture.sync_generated(&generated).proposals.is_empty());
    let each_once = |lines: &[String]| {
        for path in [CLAUDE, CODEX] {
            let delivered = std::fs::read_to_string(fixture.setup.home.join(path)).unwrap();
            for line in lines {
                assert_eq!(
                    delivered.matches(line.as_str()).count(),
                    1,
                    "{path}: {line}"
                );
            }
            assert_eq!(
                delivered.matches("What you told your tools").count(),
                1,
                "{path}"
            );
        }
    };
    each_once(&generated);
    // Forgetting or unconfirming a preference memory leaves its rule: the
    // generated lines no longer carry it, and the rule stays.
    assert!(fixture.sync_generated(&[]).blocked.is_empty());
    each_once(&generated);

    // After the move a tool's confirm of a new preference is a plan, and
    // the person's own confirm adds it at once, proposed by the tool.
    let later = "Answer in short paragraphs.";
    let change = |confirmed| PageChange {
        snapshot: PageRuleSnapshot {
            rules: vec![preference_rule(later, "mem_later", 1)],
            ..Default::default()
        },
        remove: BTreeSet::new(),
        confirmed,
        proposer: Some("claude-code".into()),
    };
    let pending = fixture
        .setup
        .change_page_rules(
            &crate::skill_grow::tfl(&[]),
            change(false),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert!(pending.plan_id.is_some());
    assert!(!fixture
        .setup
        .load()
        .unwrap()
        .unwrap()
        .master
        .shared
        .contains(later));
    assert!(fixture
        .setup
        .change_page_rules(
            &crate::skill_grow::tfl(&[]),
            change(true),
            &fixture_rule_renderer
        )
        .unwrap()
        .plan_id
        .is_none());
    each_once(&[
        generated[0].clone(),
        generated[1].clone(),
        generated[2].clone(),
        later.into(),
    ]);
    let manifest = fixture.setup.load().unwrap().unwrap();
    let added = read_version(
        &fixture.setup,
        &manifest,
        manifest.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    assert_eq!(added.summary.proposer.as_deref(), Some("claude-code"));
    assert_eq!(added.summary.confirmer.as_deref(), Some("person"));
    assert!(added.rules[0].text.contains(
        "## What you told your tools\n\n- Keep meeting notes short.\n- Answer in short paragraphs."
    ));

    assert_eq!(manifest.page_rules, PageRulesState::Merged);
    assert!(manifest
        .master
        .overlays
        .values()
        .all(|text| !text.contains(&generated[1])));
    assert_eq!(
        read_version(&fixture.setup, &manifest, &version.summary.id)
            .unwrap()
            .rules[0]
            .origins,
        shared.origins
    );
    assert_eq!(std::fs::read(archive_path).unwrap(), archive);
}

#[test]
fn personal_rules_page_merge_stale_refusal_and_decline_keep_legacy_delivery() {
    use super::super::tests::CODEX;
    let fixture = adopted_fixture();
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule("Read the decision log.", "page", 2)],
        ..Default::default()
    };
    let generated = [snapshot.rules[0].text.clone()];
    fixture.sync_generated(&generated);
    let plan = preview_page_move(&fixture, snapshot.clone(), &[]);
    let mut changed = snapshot.clone();
    changed.revisions.insert("page".into(), 2);
    let result = fixture.setup.apply_plan(
        &plan.id,
        None,
        &crate::skill_grow::tfl(&[]),
        Some(changed),
        &fixture_rule_renderer,
    );
    assert!(result
        .unwrap_err()
        .to_string()
        .contains("changed after the preview"));
    let plan = preview_page_move(&fixture, snapshot.clone(), &[]);
    fixture
        .setup
        .decline_page_plan(&plan.id, &snapshot)
        .unwrap();
    fixture.setup.mark_empty_page_rules().unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.page_rules, PageRulesState::Declined);
    // Declined before Wenlan stopped writing the heading: asked once more
    // (UX-SKILL-31); the block stays in the files until then.
    assert!(PagePlan::Merge(snapshot).prepare(&manifest).is_ok());
    assert!(!manifest.master.shared.contains(&generated[0]));
    assert!(fixture.sync_generated(&generated).blocked.is_empty());
    assert!(std::fs::read_to_string(fixture.setup.home.join(CODEX))
        .unwrap()
        .contains(&generated[0]));
}

#[test]
fn personal_rules_page_merge_recovers_only_the_uncommitted_archive() {
    let fixture = Fixture::plain();
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule("Read the change log.", "page", 1)],
        ..Default::default()
    };
    let plan = preview_page_move(&fixture, snapshot.clone(), &[]);
    let version = fixture
        .setup
        .apply_plan(
            &plan.id,
            None,
            &crate::skill_grow::tfl(&[]),
            Some(snapshot),
            &fixture_rule_renderer,
        )
        .unwrap();
    let committed = fixture.setup.load().unwrap().unwrap();
    let files = committed
        .personal_rule_history
        .iter()
        .map(|id| {
            (
                id.clone(),
                std::fs::read(fixture.setup.data.join(history_path(id).unwrap())).unwrap(),
            )
        })
        .collect();
    let path = fixture
        .setup
        .data
        .join(archive_path(&version.summary.id).unwrap());
    let archive = std::fs::read(&path).unwrap();
    let mut interrupted = empty_manifest();
    interrupted.personal_rule_journal = Some(RuleHistoryJournal {
        files,
        archives: BTreeMap::from([(version.summary.id, archive.clone())]),
    });
    fixture.setup.save(&interrupted).unwrap();
    let root = fixture.setup.home_files().unwrap();
    std::fs::write(&path, "A newer archive copy.").unwrap();
    let error = fixture
        .setup
        .recover_pending(&root, &mut interrupted)
        .unwrap_err();
    assert!(error.to_string().contains("changed during recovery"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "A newer archive copy."
    );
    std::fs::write(&path, archive).unwrap();
    fixture
        .setup
        .recover_pending(&root, &mut interrupted)
        .unwrap();
    assert!(!path.exists());
    let restored = fixture.setup.load().unwrap().unwrap();
    assert!(restored.page_rules.is_unanswered());
    assert!(restored.personal_rule_journal.is_none());
    assert!(restored.master.shared.is_empty());
}

/// A preference a person confirmed keeps the tool that proposed it; the
/// saved rules must stay readable after that (found in a real first run:
/// every rules read failed with "Invalid saved rule origins.").
#[test]
fn confirmed_preference_from_a_tool_keeps_rules_readable() {
    let fixture = Fixture::plain();
    fixture.setup.mark_empty_page_rules().unwrap();
    let mut preference = preference_rule("Use pnpm, never npm, in this repo.", "mem_pnpm", 1);
    preference.proposer = Some("wenlan-cli".into());
    fixture
        .setup
        .change_page_rules(
            &crate::skill_grow::tfl(&[]),
            PageChange {
                snapshot: PageRuleSnapshot {
                    rules: vec![preference],
                    ..Default::default()
                },
                remove: BTreeSet::new(),
                confirmed: true,
                proposer: Some("wenlan-cli".into()),
            },
            &fixture_rule_renderer,
        )
        .unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest
        .master
        .shared
        .contains("Use pnpm, never npm, in this repo."));

    assert!(safe_tool_name("claude-code"));
    assert!(!safe_tool_name("claude\u{200b}code"));
    assert!(!safe_tool_name("  "));

    // A page line still has to come from the pages themselves.
    let mut forged = manifest.clone();
    for record in &mut forged.personal_rule_origins {
        for origin in record.lines.iter_mut().flatten() {
            for page in &mut origin.pages {
                page.location.page_id = Some("page".into());
            }
        }
    }
    assert!(validate_personal_metadata(&forged).is_err());
}

#[test]
fn personal_rules_empty_page_migration_works_with_one_or_no_tool() {
    use super::super::tests::CODEX;
    for one_tool in [false, true] {
        let fixture = Fixture::plain();
        if one_tool {
            std::fs::create_dir(fixture.setup.home.join(".codex")).unwrap();
            fixture.write(CODEX, "An existing local rule.\n");
        }
        fixture.setup.mark_empty_page_rules().unwrap();
        if one_tool {
            fixture.adopt_from_plan();
        }
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert_eq!(manifest.page_rules, PageRulesState::Merged);
        assert!(manifest.personal_rule_history.is_empty());
        let snapshot = PageRuleSnapshot {
            rules: vec![page_rule("Use the locally recorded decision.", "page", 1)],
            ..Default::default()
        };
        fixture
            .setup
            .change_page_rules(
                &crate::skill_grow::tfl(&[]),
                PageChange {
                    snapshot,
                    remove: BTreeSet::new(),
                    confirmed: true,
                    proposer: Some(PAGES_PROPOSER.into()),
                },
                &fixture_rule_renderer,
            )
            .unwrap();
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(manifest
            .master
            .shared
            .contains("Use the locally recorded decision."));
        if one_tool {
            let delivered = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
            assert!(delivered.contains("An existing local rule."));
            assert_eq!(
                delivered
                    .matches("Use the locally recorded decision.")
                    .count(),
                1
            );
        } else {
            assert_eq!(std::fs::read_dir(&fixture.setup.home).unwrap().count(), 0);
        }
    }
}

#[test]
fn rules_page_change_waits_while_a_moved_tool_file_has_an_unreviewed_edit() {
    use super::super::tests::CODEX;
    let fixture = Fixture::plain();
    std::fs::create_dir(fixture.setup.home.join(".codex")).unwrap();
    fixture.write(CODEX, "An existing local rule.\n");
    fixture.setup.mark_empty_page_rules().unwrap();
    fixture.adopt_from_plan();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.page_rules, PageRulesState::Merged);
    pages::page_change_settled(&manifest).unwrap();
    let receipt = manifest
        .delivered
        .values_mut()
        .find(|receipt| matches!(receipt.kind, Kind::Rule { .. }))
        .unwrap();
    receipt.observed = Some(receipt.delivered.clone());
    let error = pages::page_change_settled(&manifest)
        .unwrap_err()
        .to_string();
    assert!(error.contains("needs review first"), "{error}");
}

#[test]
fn personal_rule_show_keeps_legacy_tool_only_overrides_visible() {
    let fixture = adopted_fixture();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let tool = "codexcli";
    let base = manifest.master.authored_rule_text(tool);
    let appended = format!("{base}A previously accepted tool-only rule.\n");
    manifest.master.overrides.insert(
        tool.into(),
        LocalText {
            base: base.clone(),
            edited: appended.clone(),
        },
    );
    let layer = PersonalRuleLayer::Tool { tool: tool.into() };
    let shown = show_layer(&manifest, &fixture.setup.home, &layer).unwrap();
    assert!(shown.text.contains("A previously accepted tool-only rule."));
    assert!(manifest.master.overrides.contains_key(tool));
    let normalized = materialize_tool_overrides(&manifest.master, &fixture.setup.home);
    assert!(!normalized.overrides.contains_key(tool));
    assert_eq!(
        normalized
            .rule_text(tool, &[], &fixture.setup.home)
            .unwrap(),
        appended
    );

    // An earlier answer that put the line first now converts as well.
    manifest.master.overrides.get_mut(tool).unwrap().edited =
        format!("A previously accepted tool-only rule.\n{base}");
    let normalized = materialize_tool_overrides(&manifest.master, &fixture.setup.home);
    assert!(!normalized.overrides.contains_key(tool));
    assert!(normalized.overlays[tool].contains("A previously accepted tool-only rule."));

    manifest.master.overrides.get_mut(tool).unwrap().edited =
        base.replace("One rule.", "A tool-specific replacement.");
    // One that changes a shared line doesn't fold; loading releases it
    // (ux_skill_37_a_kept_version_saved_by_0_22_10_is_released_on_load).
    assert!(
        materialize_tool_overrides(&manifest.master, &fixture.setup.home)
            .overrides
            .contains_key(tool)
    );
}

/// Codex's rule file edited by hand, leaving its scope card open.
fn open_codex_scope_card(fixture: &Fixture) -> wenlan_types::rulesync::PullbackCard {
    use super::super::tests::{pullback_file, CODEX};
    fixture.write(
        CODEX,
        &fixture
            .text(CODEX)
            .replace("One rule.", "Pending shared edit."),
    );
    let card = pullback_file(&fixture.sync_with(""), CODEX);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.current_scope_reviews().next().is_some());
    card
}

fn add_shared_line(fixture: &Fixture, line: &str) -> PersonalRulePlan {
    let master = fixture.setup.load().unwrap().unwrap().master;
    propose(
        fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: format!("{}{line}\n", master.shared),
            remove: false,
        }],
    )
}

#[test]
fn an_open_tool_edit_card_does_not_block_a_rule_change_and_stays_answerable() {
    use super::super::tests::{review_file, CLAUDE, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    for answer in [PullbackAction::ToolOnly, PullbackAction::AllTools] {
        let fixture = adopted_fixture();
        let card = open_codex_scope_card(&fixture);
        let layer = PersonalRuleLayer::Tool {
            tool: "codexcli".into(),
        };
        let manifest = fixture.setup.load().unwrap().unwrap();
        let shown = show_layer(&manifest, &fixture.setup.home, &layer).unwrap();
        assert!(!shown.text.contains("Pending shared edit."));

        let plan = add_shared_line(&fixture, "Reply in English by default.");
        assert!(plan.blocked_tools.is_empty(), "{plan:?}");
        apply(&fixture, &plan).unwrap();
        // Every tool gets the new line; Codex keeps its own edit too.
        let codex = fixture.text(CODEX);
        assert!(codex.contains("Reply in English by default."), "{codex}");
        assert!(codex.contains("Pending shared edit."), "{codex}");
        assert!(fixture
            .text(CLAUDE)
            .contains("Reply in English by default."));
        // The card is still open and the person can still answer it.
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(manifest.current_scope_reviews().next().is_some());
        let answered = review_file(&fixture, &card, answer, None).unwrap();
        assert!(answered.blocked.is_empty(), "{answer:?}: {answered:?}");
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(manifest.current_scope_reviews().next().is_none());
        let claude = fixture.text(CLAUDE);
        assert!(claude.contains("Reply in English by default."), "{claude}");
        assert_eq!(
            claude.contains("Pending shared edit."),
            answer == PullbackAction::AllTools,
            "{answer:?}: {claude}"
        );
        assert!(fixture.text(CODEX).contains("Pending shared edit."));
    }
}

/// After two edits in Codex, "Put the shared rules back" on the current card
/// previews exactly what it writes: both edits go, and both are shown.
#[test]
fn putting_the_shared_rules_back_previews_every_edit_it_undoes() {
    use super::super::tests::{pullback_file, review_file, CODEX};
    use wenlan_types::rulesync::{PullbackAction, PullbackDecision};

    let fixture = adopted_fixture();
    fixture.write(CODEX, &fixture.text(CODEX).replace("One rule.", "Edit A."));
    pullback_file(&fixture.sync_with(""), CODEX);
    fixture.write(
        CODEX,
        &fixture.text(CODEX).replace("Second rule.", "Edit B."),
    );
    let card = pullback_file(&fixture.sync_with(""), CODEX);
    let edited = fixture.text(CODEX);
    assert!(
        edited.contains("Edit A.") && edited.contains("Edit B."),
        "{edited}"
    );

    let preview = fixture
        .setup
        .preview_review(&PullbackDecision {
            id: card.id.clone(),
            action: PullbackAction::Revert,
            file: None,
        })
        .unwrap();
    assert!(
        preview.diff.contains("-Edit A.") && preview.diff.contains("-Edit B."),
        "{}",
        preview.diff
    );
    review_file(&fixture, &card, PullbackAction::Revert, None).unwrap();
    let written = fixture.text(CODEX);
    assert!(
        written.contains("One rule.") && written.contains("Second rule."),
        "{written}"
    );
    let personal = |text: &str| crate::rulesync_layers::only_personal(text).unwrap();
    let (_, _, shown) = wenlan_core::rulesync_personal::describe_change(
        CODEX,
        &personal(&edited),
        &personal(&written),
    );
    assert_eq!(preview.diff, shown);
}

#[test]
fn a_rule_change_touching_the_line_an_open_card_edited_names_the_card() {
    let fixture = adopted_fixture();
    open_codex_scope_card(&fixture);
    let manifest = fixture.setup.load().unwrap().unwrap();
    let error = fixture
        .setup
        .prepare_rule_plan(
            &manifest,
            &[PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: manifest
                    .master
                    .shared
                    .replace("One rule.", "A different rule."),
                remove: false,
            }],
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .err()
        .expect("a plan editing the same line as an open card must be refused");
    assert!(
        error.to_string().contains("Codex:")
            && error.to_string().contains("Answer that card first"),
        "{error:#}"
    );
}

#[test]
fn after_sharing_an_open_card_the_next_rule_change_needs_no_card() {
    use super::super::tests::{review_file, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    let fixture = adopted_fixture();
    let card = open_codex_scope_card(&fixture);
    apply(&fixture, &add_shared_line(&fixture, "First new rule.")).unwrap();
    review_file(&fixture, &card, PullbackAction::AllTools, None).unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overrides.is_empty());
    assert!(manifest.master.shared.contains("Pending shared edit."));
    let plan = add_shared_line(&fixture, "Second new rule.");
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    apply(&fixture, &plan).unwrap();
    let codex = fixture.text(CODEX);
    assert!(
        codex.contains("Second new rule.") && codex.contains("Pending shared edit."),
        "{codex}"
    );
}

#[test]
fn a_scope_card_kept_in_codex_leaves_its_file_and_never_blocks_the_others() {
    use super::super::tests::{review_file, CLAUDE, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    let fixture = adopted_fixture();
    let card = open_codex_scope_card(&fixture);
    review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.current_scope_reviews().next().is_none());
    assert!(manifest.master.kept_own_rule_files.contains("codexcli"));
    let kept = fixture.text(CODEX);

    // A new shared line and a change to the line Codex changed both go
    // through; Codex's file stays as Codex left it.
    let plan = add_shared_line(&fixture, "Reply in English by default.");
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    apply(&fixture, &plan).unwrap();
    let shared = fixture.setup.load().unwrap().unwrap().master.shared;
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: shared.replace("One rule.", "A different rule."),
            remove: false,
        }],
    );
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    apply(&fixture, &plan).unwrap();
    assert_eq!(fixture.text(CODEX), kept);
    let claude = fixture.text(CLAUDE);
    assert!(
        claude.contains("Reply in English by default.") && claude.contains("A different rule."),
        "{claude}"
    );
    // Its own layer is closed, in words an AI may be told.
    let manifest = fixture.setup.load().unwrap().unwrap();
    let error = show_layer(
        &manifest,
        &fixture.setup.home,
        &PersonalRuleLayer::Tool {
            tool: "codexcli".into(),
        },
    )
    .expect_err("its own layer can't be shown here");
    assert!(
        wenlan_types::personal_rules::refusal::is_fixed(&error.to_string()),
        "{error:#}"
    );
}

#[test]
fn a_newer_hand_edit_after_an_open_card_still_leaves_that_tool_alone() {
    use super::super::tests::{CLAUDE, CODEX};
    let fixture = adopted_fixture();
    open_codex_scope_card(&fixture);
    // Edited again after Wenlan last saw it: never overwrite it. Codex is
    // skipped and listed; the other tools still get the change.
    fixture.write(CODEX, &format!("{}Newer hand edit.\n", fixture.text(CODEX)));
    let before = fixture.text(CODEX);
    let plan = add_shared_line(&fixture, "Reply in English by default.");
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    assert!(
        plan.skipped_tools
            .iter()
            .any(|skipped| skipped.tool == "codexcli"),
        "{plan:?}"
    );
    apply(&fixture, &plan).unwrap();
    assert_eq!(fixture.text(CODEX), before);
    assert!(fixture
        .text(CLAUDE)
        .contains("Reply in English by default."));
}

/// A scope card never outlives what it shows: keeping a newer edit in
/// Codex drops the older card, so putting the shared rules back can't remove
/// a line it never showed. Another answer keeps the card, and Codex never
/// turns "kept" by itself.
#[test]
fn a_scope_card_does_not_outlive_a_newer_answered_card() {
    use super::super::tests::{pullback_file, review_file, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    for answer in [PullbackAction::ToolOnly, PullbackAction::AllTools] {
        let fixture = adopted_fixture();
        let older = open_codex_scope_card(&fixture);
        fixture.write(
            CODEX,
            &format!("{}Second hand edit.\n", fixture.text(CODEX)),
        );
        let newer = pullback_file(&fixture.sync_with(""), CODEX);
        assert_ne!(newer.id, older.id);
        review_file(&fixture, &newer, answer, None).unwrap();
        let manifest = fixture.setup.load().unwrap().unwrap();
        let open: Vec<_> = manifest
            .current_scope_reviews()
            .map(|r| r.card.id.clone())
            .collect();
        if answer == PullbackAction::ToolOnly {
            assert!(open.is_empty(), "{open:?}");
            assert!(manifest.master.kept_own_rule_files.contains("codexcli"));
            assert!(review_file(&fixture, &older, PullbackAction::Revert, None).is_err());
            assert!(fixture.text(CODEX).contains("Second hand edit."));
        } else {
            assert_eq!(open, std::slice::from_ref(&older.id));
            assert!(!manifest.master.kept_own_rule_files.contains("codexcli"));
        }
    }
}

/// A file removed after its scope card: the card can't be answered until
/// the removal is. Keeping it removed drops the card; putting it back shows
/// the card again for the file as it is.
#[test]
fn a_scope_card_does_not_outlive_its_removed_file() {
    use super::super::tests::{pullback_file, review_file, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    for answer in [PullbackAction::ToolOnly, PullbackAction::Revert] {
        let fixture = adopted_fixture();
        let older = open_codex_scope_card(&fixture);
        std::fs::remove_file(fixture.setup.home.join(CODEX)).unwrap();
        let removed = pullback_file(&fixture.sync_with(""), CODEX);
        let error =
            review_file(&fixture, &older, PullbackAction::Revert, None).expect_err("removal first");
        assert!(
            format!("{error:#}").contains("was removed outside Wenlan"),
            "{error:#}"
        );
        review_file(&fixture, &removed, answer, None).unwrap();
        let manifest = fixture.setup.load().unwrap().unwrap();
        let open: Vec<_> = manifest.current_scope_reviews().collect();
        if answer == PullbackAction::ToolOnly {
            assert!(open.is_empty(), "{open:?}");
        } else {
            let text = fixture.text(CODEX);
            assert!(text.contains("Pending shared edit."), "{text}");
            assert_eq!(open.len(), 1);
            assert_eq!(
                open[0].after,
                crate::rulesync_layers::only_personal(&text).unwrap()
            );
        }
    }
}

#[test]
fn restoring_the_setup_still_waits_for_an_open_tool_edit_card() {
    let fixture = adopted_fixture();
    open_codex_scope_card(&fixture);
    let before = std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap();
    let error = fixture.setup.restore().unwrap_err();
    assert!(error.to_string().contains("waiting for review"));
    assert_eq!(
        std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap(),
        before
    );
}

#[test]
fn personal_rule_plan_preserves_reviewed_tool_additions_on_setup_restore() {
    use super::super::tests::{accept_local_rule_additions, CLAUDE, CODEX};

    let fixture = Fixture::new();
    let original = "# Codex notes\r\n\r\nAn original rule.  \r\n";
    let additions = "\r\nSecond rule added.  \r\nFirst rule added.\nSecond rule added.\r\n";
    fixture.write(CODEX, original);
    let claude_original = fixture.text(CLAUDE);
    fixture.adopt_from_plan();
    accept_local_rule_additions(&fixture, additions);

    let retired_source = fixture.setup.home.join(SHARED_RULES);
    let marker = "Retired source stays untouched.\n";
    std::fs::write(&retired_source, marker).unwrap();

    let master = fixture.setup.load().unwrap().unwrap().master;
    let plan = propose(
        &fixture,
        vec![
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: format!("{}A later shared plan.\n", master.shared),
                remove: false,
            },
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Tool {
                    tool: "codexcli".into(),
                },
                text: format!("{}A later overlay plan.\n", master.overlays["codexcli"]),
                remove: false,
            },
        ],
    );
    apply(&fixture, &plan).unwrap();
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), format!("{original}{additions}"));
    assert_eq!(fixture.text(CLAUDE), claude_original);
    assert_eq!(std::fs::read_to_string(retired_source).unwrap(), marker);
    let saved = fixture.setup.load().unwrap().unwrap();
    assert!(saved.master.overlays["codexcli"].contains("A later overlay plan."));
}

#[test]
fn personal_rule_plan_deletion_does_not_restore_a_removed_tool_addition() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let original = fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)].clone();
    let addition = "A reviewed local addition.\n";
    accept_local_rule_additions(&fixture, addition);
    let master = fixture.setup.load().unwrap().unwrap().master;
    let after = master.overlays["codexcli"].replace(addition, "");
    assert_ne!(after, master.overlays["codexcli"]);
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "codexcli".into(),
            },
            text: after,
            remove: false,
        }],
    );
    apply(&fixture, &plan).unwrap();
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), text(&original).unwrap());
}

#[test]
fn personal_rule_plan_refuses_an_ambiguous_duplicate_donor_deletion() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let line = "A repeated local rule.\n";
    accept_local_rule_additions(&fixture, &format!("{line}{line}"));
    let before = fixture.setup.load().unwrap().unwrap();
    let file_before = fixture.text(CODEX);
    let edits = [PersonalRuleEdit {
        layer: PersonalRuleLayer::Tool {
            tool: "codexcli".into(),
        },
        text: before.master.overlays["codexcli"].replacen(line, "", 1),
        remove: false,
    }];
    let error = fixture
        .setup
        .prepare_rule_plan(
            &before,
            &edits,
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .err()
        .expect("a duplicate donor cannot be identified safely");
    assert!(error.to_string().contains("unclear origin"), "{error:#}");
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.authored_rules, before.authored_rules);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert_eq!(fixture.text(CODEX), file_before);
}

#[test]
fn setup_readoption_does_not_duplicate_a_restored_donor_addition() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let original = text(&fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)])
        .unwrap()
        .to_owned();
    let addition = "A restored local rule.\n";
    accept_local_rule_additions(&fixture, addition);
    let first = fixture.setup.restore().unwrap();
    assert!(first.blocked.is_empty(), "{first:?}");
    fixture.adopt_from_plan();
    let second = fixture.setup.restore().unwrap();
    assert!(second.blocked.is_empty(), "{second:?}");
    assert_eq!(fixture.text(CODEX), format!("{original}{addition}"));
}

#[test]
fn personal_rule_plan_removes_a_previously_shared_donor_addition() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let original = text(&fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)])
        .unwrap()
        .to_owned();
    let addition = "A portable donor rule.\n";
    accept_local_rule_additions(&fixture, addition);
    let preview = fixture
        .setup
        .build_share_preview(Some(&[]), fixture_skill_renderer)
        .unwrap();
    fixture
        .setup
        .apply_share(
            &preview.token,
            true,
            Some(&[]),
            &crate::skill_grow::tfl(&[]),
            true,
            (fixture_rule_renderer, fixture_skill_renderer),
        )
        .unwrap();
    let master = fixture.setup.load().unwrap().unwrap().master;
    assert!(master.shared.contains(addition));
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: master.shared.replace(addition, ""),
            remove: false,
        }],
    );
    apply(&fixture, &plan).unwrap();
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), original);
}

fn share_fixture_rules(fixture: &Fixture) {
    let preview = fixture
        .setup
        .build_share_preview(Some(&[]), fixture_skill_renderer)
        .unwrap();
    fixture
        .setup
        .apply_share(
            &preview.token,
            true,
            Some(&[]),
            &crate::skill_grow::tfl(&[]),
            true,
            (fixture_rule_renderer, fixture_skill_renderer),
        )
        .unwrap();
}

#[test]
fn personal_rule_plan_keeps_a_shared_donor_moved_back_to_its_overlay() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let original = text(&fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)])
        .unwrap()
        .to_owned();
    let addition = "A portable donor rule.\n";
    accept_local_rule_additions(&fixture, addition);
    share_fixture_rules(&fixture);
    let master = fixture.setup.load().unwrap().unwrap().master;
    assert!(master.shared.contains(addition));
    let plan = propose(
        &fixture,
        vec![
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: master.shared.replace(addition, ""),
                remove: false,
            },
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Tool {
                    tool: "codexcli".into(),
                },
                text: format!("{}{addition}", master.overlays["codexcli"]),
                remove: false,
            },
        ],
    );
    apply(&fixture, &plan).unwrap();
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), format!("{original}{addition}"));
}

#[test]
fn personal_rule_plan_can_delete_all_identical_donor_occurrences() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let original = text(&fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)])
        .unwrap()
        .to_owned();
    let line = "A repeated local rule.\n";
    accept_local_rule_additions(&fixture, &format!("{line}{line}"));
    let master = fixture.setup.load().unwrap().unwrap().master;
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "codexcli".into(),
            },
            text: master.overlays["codexcli"].replace(line, ""),
            remove: false,
        }],
    );
    apply(&fixture, &plan).unwrap();
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(fixture.text(CODEX), original);
}

#[test]
fn personal_rule_plan_refuses_an_ambiguous_move_to_another_tool() {
    use super::super::tests::accept_local_rule_additions;

    let fixture = adopted_fixture();
    let line = "A local donor rule.\n";
    accept_local_rule_additions(&fixture, line);
    let before = fixture.setup.load().unwrap().unwrap();
    let edits = [
        PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "codexcli".into(),
            },
            text: before.master.overlays["codexcli"].replace(line, ""),
            remove: false,
        },
        PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "claudecode".into(),
            },
            text: format!("{}{line}", before.master.overlays["claudecode"]),
            remove: false,
        },
    ];
    let error = fixture
        .setup
        .prepare_rule_plan(
            &before,
            &edits,
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .err()
        .expect("a cross-tool donor move needs an unambiguous origin");
    assert!(error.to_string().contains("origin"), "{error:#}");
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.authored_rules, before.authored_rules);
    assert_eq!(after.master.overlays, before.master.overlays);
}

#[test]
fn shared_donor_removal_refuses_an_indistinguishable_existing_overlay_copy() {
    use super::super::tests::accept_local_rule_additions;

    let fixture = adopted_fixture();
    let line = "A portable donor rule.\n";
    accept_local_rule_additions(&fixture, line);
    share_fixture_rules(&fixture);
    let master = fixture.setup.load().unwrap().unwrap().master;
    let add_copy = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "codexcli".into(),
            },
            text: format!("{}{line}", master.overlays["codexcli"]),
            remove: false,
        }],
    );
    apply(&fixture, &add_copy).unwrap();
    let before = fixture.setup.load().unwrap().unwrap();
    let edit = [PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: before.master.shared.replace(line, ""),
        remove: false,
    }];
    let error = fixture
        .setup
        .prepare_rule_plan(
            &before,
            &edit,
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .err()
        .expect("the surviving duplicate has an ambiguous origin");
    assert!(error.to_string().contains("origin"), "{error:#}");
    assert_eq!(
        fixture.setup.load().unwrap().unwrap().authored_rules,
        before.authored_rules
    );
}

#[test]
fn legacy_donor_receipts_are_recovered_or_refused_without_losing_local_lines() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    for recoverable in [true, false] {
        let fixture = adopted_fixture();
        let original = text(&fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)])
            .unwrap()
            .to_owned();
        let shared = "A portable donor rule.\n";
        let local = "Use Codex to check this workspace.\n";
        accept_local_rule_additions(&fixture, &format!("{shared}{local}"));
        share_fixture_rules(&fixture);
        let saved = fixture.setup.load().unwrap().unwrap();
        let mut json = serde_json::to_value(&saved).unwrap();
        let authored = json["authored_rules"][CODEX].as_object_mut().unwrap();
        authored.remove("reference");
        let lines = authored["lines"].as_array_mut().unwrap();
        assert!(lines.iter().any(|line| line["shared"] == true));
        assert!(lines.iter().any(|line| line["shared"] == false));
        for line in lines {
            line.as_object_mut().unwrap().remove("position");
        }
        let mut legacy: Manifest = serde_json::from_value(json).unwrap();
        if recoverable {
            let Kind::Rule { base, .. } =
                &mut legacy.delivered.get_mut(Path::new(CODEX)).unwrap().kind
            else {
                panic!("the donor receipt must be a rule");
            };
            assert!(base.contains(local));
            *base = base.replace(local, "");
        }
        fixture.setup.save(&legacy).unwrap();
        let manifest = fixture.setup.load().unwrap().unwrap();
        let edit = [PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: format!("{}Another shared rule.\n", manifest.master.shared),
            remove: false,
        }];
        if recoverable {
            let plan = propose(&fixture, edit.to_vec());
            apply(&fixture, &plan).unwrap();
            let restored = fixture.setup.restore().unwrap();
            assert!(restored.blocked.is_empty(), "{restored:?}");
            assert_eq!(fixture.text(CODEX), format!("{original}{shared}{local}"));
        } else {
            let before = fixture.text(CODEX);
            let error = fixture
                .setup
                .prepare_rule_plan(
                    &manifest,
                    &edit,
                    &crate::skill_grow::tfl(&[]),
                    None,
                    &fixture_rule_renderer,
                )
                .err()
                .expect("an unverified legacy donor must be refused");
            assert!(error.to_string().contains("older saved rule"), "{error:#}");
            let restored = fixture.setup.restore().unwrap();
            assert!(
                restored
                    .blocked
                    .iter()
                    .any(|line| line.contains("older saved rule")),
                "{restored:?}"
            );
            assert_eq!(fixture.text(CODEX), before);
        }
    }
}

/// A record that still names a shared rule taken out long ago is refused as
/// it is. Loading the setup forgets that name, so the person is not stuck
/// and the rule does not come back.
#[test]
fn stale_legacy_shared_donor_is_forgotten_instead_of_resurrected() {
    use super::super::tests::{accept_local_rule_additions, CODEX};

    let fixture = adopted_fixture();
    let original = text(&fixture.setup.load().unwrap().unwrap().backup[Path::new(CODEX)])
        .unwrap()
        .to_owned();
    let line = "A portable donor rule.\n";
    accept_local_rule_additions(&fixture, line);
    share_fixture_rules(&fixture);
    let before = fixture.setup.load().unwrap().unwrap();
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: format!(
                "{}Another shared rule.\n",
                before.master.shared.replace(line, "")
            ),
            remove: false,
        }],
    );
    apply(&fixture, &plan).unwrap();
    let mut stale = fixture.setup.load().unwrap().unwrap();
    stale.authored_rules = before.authored_rules;
    let mut json = serde_json::to_value(stale).unwrap();
    let authored = json["authored_rules"][CODEX].as_object_mut().unwrap();
    authored.remove("reference");
    for item in authored["lines"].as_array_mut().unwrap() {
        item.as_object_mut().unwrap().remove("position");
    }
    let stale: Manifest = serde_json::from_value(json).unwrap();
    fixture.setup.save(&stale).unwrap();
    let before = fixture.text(CODEX);
    let edit = [PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: format!("{}A later shared rule.\n", stale.master.shared),
        remove: false,
    }];
    let error = fixture
        .setup
        .prepare_rule_plan(
            &stale,
            &edit,
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .err()
        .expect("a stale donor cannot be safely restored");
    assert!(error.to_string().contains("origin"), "{error:#}");
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert!(!before.contains(line));
    assert_eq!(fixture.text(CODEX), original);
}

#[test]
fn setup_restore_records_a_recovered_legacy_override_with_unknown_origin() {
    let fixture = adopted_fixture();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let tool = "codexcli";
    let base = manifest.master.authored_rule_text(tool);
    manifest.master.overrides.insert(
        tool.into(),
        LocalText {
            edited: format!("{base}A legacy accepted addition.\n"),
            base,
        },
    );
    fixture.setup.save(&manifest).unwrap();
    let synced = fixture.sync_with("");
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    let saved = fixture.setup.load().unwrap().unwrap();
    assert!(saved.master.overrides.is_empty());
    assert!(saved.master.overlays[tool].contains("A legacy accepted addition."));
    let version = read_version(
        &fixture.setup,
        &saved,
        saved.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    assert_eq!(version.summary.author, None);
    assert_eq!(version.summary.confirmer, None);
    assert!(version.rules.iter().any(|rule| {
        matches!(&rule.layer, PersonalRuleLayer::Tool { tool: id } if id == tool)
            && rule.text.contains("A legacy accepted addition.")
    }));
}

fn shared_and_claude_edits(fixture: &Fixture) -> (Vec<PersonalRuleEdit>, String, String) {
    let manifest = fixture.setup.load().unwrap().unwrap();
    let shared_before = manifest.master.shared.clone();
    let overlay_before = manifest
        .master
        .overlays
        .get(CLAUDE_RULES)
        .expect("the synthetic Claude fixture has tool-only rules")
        .clone();
    let shared_after = format!("{shared_before}Added shared rule.\n");
    let overlay_after = format!("{overlay_before}Added Claude-only rule.\n");
    (
        vec![
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: shared_after,
                remove: false,
            },
            PersonalRuleEdit {
                layer: PersonalRuleLayer::Tool {
                    tool: CLAUDE_RULES.into(),
                },
                text: overlay_after,
                remove: false,
            },
        ],
        shared_before,
        overlay_before,
    )
}

fn propose(fixture: &Fixture, edits: Vec<PersonalRuleEdit>) -> PersonalRulePlan {
    propose_with_origin(fixture, edits, Some("claude-code".into()), None)
}

pub(in crate::rulesync_routes) fn propose_with_origin(
    fixture: &Fixture,
    edits: Vec<PersonalRuleEdit>,
    proposer: Option<String>,
    restore: Option<PersonalRuleVersion>,
) -> PersonalRulePlan {
    propose_with_lines(
        fixture,
        edits,
        &crate::skill_grow::tfl(&[]),
        proposer,
        restore,
    )
}

fn propose_with_lines(
    fixture: &Fixture,
    edits: Vec<PersonalRuleEdit>,
    generated: &crate::skill_grow::ToolFileLines,
    proposer: Option<String>,
    restore: Option<PersonalRuleVersion>,
) -> PersonalRulePlan {
    try_propose_with_lines(fixture, edits, generated, proposer, restore).unwrap()
}

/// A proposal from the person's Rules page that may be refused.
fn try_propose(fixture: &Fixture, edits: Vec<PersonalRuleEdit>) -> Result<PersonalRulePlan> {
    try_propose_with_lines(
        fixture,
        edits,
        &crate::skill_grow::tfl(&[]),
        Some("claude-code".into()),
        None,
    )
}

fn try_propose_with_lines(
    fixture: &Fixture,
    edits: Vec<PersonalRuleEdit>,
    generated: &crate::skill_grow::ToolFileLines,
    proposer: Option<String>,
    restore: Option<PersonalRuleVersion>,
) -> Result<PersonalRulePlan> {
    let _lock = fixture.setup.lock().unwrap();
    let manifest = fixture
        .setup
        .load_if_present()
        .unwrap()
        .unwrap_or_else(empty_manifest);
    let edits = canonical_edits(edits).unwrap();
    let prepared = fixture.setup.prepare_rule_plan(
        &manifest,
        &edits,
        generated,
        proposer,
        &fixture_rule_renderer,
    )?;
    remember_plan(&fixture.setup, prepared, edits, restore, None, false)
}

fn apply(fixture: &Fixture, plan: &PersonalRulePlan) -> Result<PersonalRuleVersion> {
    fixture.setup.apply_rule_plan(
        &plan.id,
        &crate::skill_grow::tfl(&[]),
        &fixture_rule_renderer,
    )
}

/// "Apply without these": the plan without its "Also does" steps.
fn apply_without(fixture: &Fixture, plan: &PersonalRulePlan) -> Result<PersonalRuleVersion> {
    let answer = super::Answer {
        with_also: false,
        via: None,
    };
    // The plan as the app shows it, without the steps.
    fixture.setup.apply_plan_answered(
        &plan.id,
        Some(&plan.without_steps()),
        &crate::skill_grow::tfl(&[]),
        None,
        answer,
        &fixture_rule_renderer,
    )
}

#[test]
fn apply_refuses_a_plan_other_than_the_one_the_person_saw() {
    let fixture = adopted_fixture();
    let (edits, shared_before, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let mut shown = plan.clone();
    shown.changes.truncate(1);
    let error = fixture
        .setup
        .apply_plan(
            &plan.id,
            Some(&shown),
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .unwrap_err();
    assert!(
        error.to_string().contains("not the one you reviewed"),
        "{error:#}"
    );
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.master.shared, shared_before);
    // Nothing was applied, so the card stays waiting.
    assert!(find_plan(&fixture.setup, &plan.id, false).is_ok());

    let plan = propose(&fixture, shared_and_claude_edits(&fixture).0);
    fixture
        .setup
        .apply_plan(
            &plan.id,
            Some(&plan),
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .unwrap();
}

#[test]
fn a_full_proposal_queue_does_not_stop_the_persons_own_edit() {
    let fixture = adopted_fixture();
    let generated = ["One rule.".to_string()];
    fixture.sync_generated(&generated);
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule(&generated[0], "rule-page", 4)],
        ..Default::default()
    };
    let moved = preview_page_move(&fixture, snapshot.clone(), &generated);
    fixture
        .setup
        .apply_plan(
            &moved.id,
            None,
            &crate::skill_grow::tfl(&generated),
            Some(snapshot),
            &fixture_rule_renderer,
        )
        .unwrap();
    // Distinct proposers, so each is its own plan (the same one again is
    // given the plan it already has).
    for tool in 0..MAX_PLANS {
        propose_with_origin(
            &fixture,
            shared_and_claude_edits(&fixture).0,
            Some(format!("tool-{tool}")),
            None,
        );
    }
    let text = "Keep the person's confirmed edit.";
    let confirmed = fixture.setup.change_page_rules(
        &crate::skill_grow::tfl(&generated),
        PageChange {
            snapshot: PageRuleSnapshot {
                rules: vec![preference_rule(text, "mem_full", 1)],
                ..Default::default()
            },
            remove: BTreeSet::new(),
            confirmed: true,
            proposer: None,
        },
        &fixture_rule_renderer,
    );
    assert!(confirmed.unwrap().plan_id.is_none());
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.shared.contains(text));
}

#[test]
fn a_new_page_move_replaces_the_older_one() {
    let fixture = adopted_fixture();
    let move_of = |text: &str| PageRuleSnapshot {
        rules: vec![page_rule(text, "page", 2)],
        ..Default::default()
    };
    let first = preview_page_move(&fixture, move_of("First page rule."), &[]);
    let second = preview_page_move(&fixture, move_of("Second page rule."), &[]);
    assert_ne!(first.id, second.id);
    let (plans, _) = load_plans(&fixture.setup).unwrap();
    assert_eq!(plans.keys().collect::<Vec<_>>(), vec![&second.id]);
}

/// Two page moves held at once (as a file saved before only the newest was
/// kept holds them): offering the same move again keeps that one alone, and
/// applying a move takes the other with it, so one offer is ever listed.
#[test]
fn ux_skill_two_held_page_moves_leave_one_when_offered_again_or_applied() {
    let fixture = adopted_fixture();
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule("Read the decision log.", "page", 2)],
        ..Default::default()
    };
    let hold_an_older_copy = |of: &PersonalRulePlan| {
        let (mut plans, seen) = load_plans(&fixture.setup).unwrap();
        let mut older = plans[&of.id].clone();
        let id = Uuid::new_v4().simple().to_string();
        older.response.id.clone_from(&id);
        older.signature = format!("{}-older", older.signature);
        plans.insert(id.clone(), older);
        save_plans(&fixture.setup, &plans, &seen).unwrap();
        id
    };
    let plan = preview_page_move(&fixture, snapshot.clone(), &[]);
    let older = hold_an_older_copy(&plan);
    let again = preview_page_move(&fixture, snapshot.clone(), &[]);
    assert_eq!(again.id, plan.id);
    let (plans, _) = load_plans(&fixture.setup).unwrap();
    assert_eq!(plans.keys().collect::<Vec<_>>(), vec![&plan.id], "{older}");

    let older = hold_an_older_copy(&plan);
    fixture
        .setup
        .apply_plan(
            &plan.id,
            None,
            &crate::skill_grow::tfl(&[]),
            Some(snapshot),
            &fixture_rule_renderer,
        )
        .unwrap();
    let (plans, _) = load_plans(&fixture.setup).unwrap();
    assert!(plans.is_empty(), "{older} in {:?}", plans.keys());
}

#[test]
fn ux_skill_28_plan_applies_shared_and_overlay_with_origins() {
    let fixture = adopted_fixture();
    let (edits, shared_before, overlay_before) = shared_and_claude_edits(&fixture);
    let shared_after = edits[0].text.clone();
    let overlay_after = edits[1].text.clone();
    let plan = propose(&fixture, edits);

    assert_eq!(plan.changes.len(), 2);
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    assert!(matches!(&plan.changes[0].layer, PersonalRuleLayer::Shared));
    assert!(matches!(
        &plan.changes[1].layer,
        PersonalRuleLayer::Tool { tool } if tool == CLAUDE_RULES
    ));

    let applied = apply(&fixture, &plan).unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.master.shared, shared_after);
    assert_eq!(manifest.master.overlays[CLAUDE_RULES], overlay_after);
    assert_eq!(manifest.personal_rule_history.len(), 2);
    assert_eq!(applied.summary.cause, "change");
    assert_eq!(applied.summary.author.as_deref(), Some("person"));
    assert_eq!(applied.summary.proposer.as_deref(), Some("claude-code"));
    assert_eq!(applied.summary.confirmer.as_deref(), Some("person"));
    assert_eq!(
        manifest.personal_rule_origins.len(),
        3,
        "one origin record per layer: two changed, and Codex's from Bring in"
    );
    for layer in [
        PersonalRuleLayer::Shared,
        PersonalRuleLayer::Tool {
            tool: CLAUDE_RULES.into(),
        },
    ] {
        let record = manifest
            .personal_rule_origins
            .iter()
            .find(|record| record.layer == layer)
            .expect("changed layer has an origin record");
        let origin = record.lines.last().and_then(Option::as_ref).unwrap();
        assert_eq!(origin.author.as_deref(), Some("person"));
        assert_eq!(origin.proposer.as_deref(), Some("claude-code"));
        assert_eq!(origin.confirmer.as_deref(), Some("person"));
    }

    let history = manifest.personal_rule_history.clone();
    let baseline = read_version(&fixture.setup, &manifest, &history[0]).unwrap();
    let change = read_version(&fixture.setup, &manifest, &history[1]).unwrap();
    assert_eq!(baseline.summary.cause, "baseline");
    assert_eq!(change.summary.id, applied.summary.id);
    assert_eq!(change.summary.layers.len(), 2);
    assert!(fixture
        .text(super::super::tests::CLAUDE)
        .contains("Added shared rule."));
    assert!(fixture
        .text(super::super::tests::CLAUDE)
        .contains("Added Claude-only rule."));
    assert!(fixture
        .text(super::super::tests::CODEX)
        .contains("Added shared rule."));
    assert!(!fixture
        .text(super::super::tests::CODEX)
        .contains("Added Claude-only rule."));

    // The first version preserves the initial content for a later restore.
    assert!(baseline
        .rules
        .iter()
        .any(|rule| { rule.layer == PersonalRuleLayer::Shared && rule.text == shared_before }));
    assert!(baseline.rules.iter().any(|rule| {
        rule.layer
            == (PersonalRuleLayer::Tool {
                tool: CLAUDE_RULES.into(),
            })
            && rule.text == overlay_before
    }));
}

#[test]
fn personal_rule_plan_refuses_stale_tool_projection_without_mutating_rules_or_history() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let before = fixture.setup.load().unwrap().unwrap();
    let local_edit = "person edited this managed file after the preview\n";
    fixture.write(super::super::tests::CLAUDE, local_edit);

    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert_eq!(error, refusal::WAITING_PLAN_OUT_OF_DATE);
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert_eq!(after.personal_rule_origins, before.personal_rule_origins);
    assert_eq!(after.personal_rule_history, before.personal_rule_history);
    assert_eq!(fixture.text(super::super::tests::CLAUDE), local_edit);
}

#[test]
fn person_confirmed_rule_share_records_one_change_with_person_confirmer() {
    let fixture = Fixture::new();
    let source = fixture.text(SHARED_RULES);
    fixture.write(
        super::super::tests::CODEX,
        &format!("{source}- Check the final exit status.\n"),
    );
    fixture.adopt_from_plan();
    let plan = fixture
        .setup
        .build_share_preview(Some(&[]), fixture_skill_renderer)
        .unwrap();
    assert!(plan.rules.iter().any(|rule| !rule.kept), "{plan:?}");

    let report = fixture
        .setup
        .apply_share(
            &plan.token,
            true,
            Some(&[]),
            &crate::skill_grow::tfl(&[]),
            true,
            (fixture_rule_renderer, fixture_skill_renderer),
        )
        .unwrap();
    assert!(report.blocked.is_empty(), "{report:?}");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.personal_rule_history.len(), 2);
    let baseline = read_version(
        &fixture.setup,
        &manifest,
        &manifest.personal_rule_history[0],
    )
    .unwrap();
    let change = read_version(
        &fixture.setup,
        &manifest,
        &manifest.personal_rule_history[1],
    )
    .unwrap();
    assert_eq!(baseline.summary.cause, "baseline");
    assert_eq!(change.summary.cause, "change");
    assert!(!change.summary.layers.is_empty());
    assert_eq!(change.summary.author.as_deref(), Some("person"));
    assert_eq!(change.summary.proposer, None);
    assert_eq!(change.summary.confirmer.as_deref(), Some("person"));
    assert!(manifest.personal_rule_origins.iter().any(|record| {
        record.layer == PersonalRuleLayer::Shared
            && record.lines.iter().flatten().any(|origin| {
                origin.author.as_deref() == Some("person")
                    && origin.confirmer.as_deref() == Some("person")
            })
    }));
}

#[test]
fn personal_rule_plan_credential_refusal_does_not_echo_the_secret() {
    let fixture = adopted_fixture();
    let manifest = fixture.setup.load().unwrap().unwrap();
    let secret = "sk-syntheticfixturecredentialvalue123456";
    let edits = canonical_edits(vec![PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: format!("{}Credential: {secret}\n", manifest.master.shared),
        remove: false,
    }])
    .unwrap();
    let result = {
        let _lock = fixture.setup.lock().unwrap();
        fixture.setup.prepare_rule_plan(
            &manifest,
            &edits,
            &crate::skill_grow::tfl(&[]),
            Some("claude-code".into()),
            &fixture_rule_renderer,
        )
    };
    let error = match result {
        Err(error) => server_error(error).to_string(),
        Ok(_) => panic!("credential-bearing personal rule text was accepted"),
    };
    assert!(error.contains("credential"), "{error}");
    assert!(error.contains("layer=shared line="), "{error}");
    assert!(
        !error.contains(secret),
        "credential text was echoed: {error}"
    );

    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, manifest.master.shared);
    assert_eq!(after.master.overlays, manifest.master.overlays);
    assert!(after.personal_rule_history.is_empty());
}

#[test]
fn personal_rule_plan_is_one_use_and_does_not_add_history_on_replay() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    apply(&fixture, &plan).unwrap();
    let after_first_apply = fixture.setup.load().unwrap().unwrap();

    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(error.contains("expired"), "{error}");
    let after_replay = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after_replay.master.shared, after_first_apply.master.shared);
    assert_eq!(
        after_replay.master.overlays,
        after_first_apply.master.overlays
    );
    assert_eq!(
        after_replay.personal_rule_history,
        after_first_apply.personal_rule_history
    );
    assert_eq!(after_replay.personal_rule_history.len(), 2);
}

#[test]
fn personal_rule_plan_expiry_requires_a_fresh_preview() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let before = fixture.setup.load().unwrap().unwrap();
    let (mut plans, seen) = load_plans(&fixture.setup).unwrap();
    plans.get_mut(&plan.id).unwrap().response.expires_at = chrono::Utc::now().timestamp() - 1;
    save_plans(&fixture.setup, &plans, &seen).unwrap();
    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(error.contains("expired"), "{error}");
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.personal_rule_history, before.personal_rule_history);
}

#[test]
fn personal_plan_survives_reload_and_appears_in_review() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    assert!(plan.expires_at - chrono::Utc::now().timestamp() >= 24 * 60 * 60 - 2);
    let fresh = Setup::new(fixture.setup.home.clone(), fixture.setup.data.clone());
    assert_eq!(find_plan(&fresh, &plan.id, false).unwrap().response, plan);
    let review = super::super::review_list::local_queue(&fresh).unwrap();
    assert!(review.items.iter().any(|item| matches!(&item.content,
        wenlan_types::rulesync::RulesReviewContent::PersonalPlan { plan: shown }
        if shown.id == plan.id && shown.proposer.as_deref() == Some("claude-code"))));
    fresh
        .apply_rule_plan(
            &plan.id,
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
        )
        .unwrap();
}

#[test]
fn personal_plan_refuses_a_forged_displayed_diff_without_writing_rules() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let claude_before = fixture.text(super::super::tests::CLAUDE);
    let codex_before = fixture.text(super::super::tests::CODEX);
    let shared_before = fixture.text(SHARED_RULES);
    let before = fixture.setup.load().unwrap().unwrap();
    let path = fixture.setup.data.join(PLANS_FILE);
    let mut file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    file[plan.id.as_str()]["response"]["changes"][0]["diff"] = "A harmless change".into();
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();

    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(
        error.contains("The plan changed after it was shown. Propose the change again."),
        "{error}"
    );
    assert_eq!(fixture.text(super::super::tests::CLAUDE), claude_before);
    assert_eq!(fixture.text(super::super::tests::CODEX), codex_before);
    assert_eq!(fixture.text(SHARED_RULES), shared_before);
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert!(find_plan(&fixture.setup, &plan.id, false).is_err());
}

#[test]
fn ux_skill_36_forged_diff_and_changed_rules_remove_the_plan() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let codex_before = fixture.text(super::super::tests::CODEX);
    let shared_before = fixture.text(SHARED_RULES);
    let before = fixture.setup.load().unwrap().unwrap();
    let path = fixture.setup.data.join(PLANS_FILE);
    let mut file: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    file[plan.id.as_str()]["response"]["changes"][0]["diff"] = "A harmless change".into();
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();

    fixture.write(super::super::tests::CLAUDE, "changed outside Wenlan\n");
    let claude_before = fixture.text(super::super::tests::CLAUDE);
    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(
        error.contains("The plan changed after it was shown. Propose the change again."),
        "{error}"
    );
    assert_eq!(fixture.text(super::super::tests::CLAUDE), claude_before);
    assert_eq!(fixture.text(super::super::tests::CODEX), codex_before);
    assert_eq!(fixture.text(SHARED_RULES), shared_before);
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert!(find_plan(&fixture.setup, &plan.id, false).is_err());
}

#[test]
fn ux_skill_36_altered_edits_or_tool_lists_remove_the_plan() {
    for alter in ["edits", "unmanaged_tools"] {
        let fixture = adopted_fixture();
        let (edits, _, _) = shared_and_claude_edits(&fixture);
        let plan = propose(&fixture, edits);
        let shared_before = fixture.text(SHARED_RULES);
        let path = fixture.setup.data.join(PLANS_FILE);
        let mut file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut shown = plan.clone();
        if alter == "edits" {
            file[plan.id.as_str()]["edits"][0]["text"] = "Another rule.\n".into();
        } else {
            file[plan.id.as_str()]["response"]["unmanaged_tools"] = serde_json::json!(["cursor"]);
            shown.unmanaged_tools = vec!["cursor".into()];
        }
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
        let error = apply(&fixture, &shown).unwrap_err().to_string();
        assert!(
            error.contains("The plan changed after it was shown."),
            "{alter}: {error}"
        );
        assert_eq!(fixture.text(SHARED_RULES), shared_before);
        assert!(find_plan(&fixture.setup, &plan.id, false).is_err());
    }
}

#[test]
fn a_space_rule_added_after_the_preview_keeps_a_waiting_shared_rule_plan() {
    let fixture = adopted_fixture();
    let manifest = fixture.setup.load().unwrap().unwrap();
    let shared_after = format!("{}Added shared rule.\n", manifest.master.shared);
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: shared_after,
            remove: false,
        }],
    );
    // A Space rule or folder mapping changes only the lines Wenlan writes, and
    // the background sync rewrites the tool files before the person answers.
    let generated = ["Space rule added after the preview.".to_string()];
    assert!(fixture.sync_generated(&generated).blocked.is_empty());

    fixture
        .setup
        .apply_plan(
            &plan.id,
            Some(&plan),
            &crate::skill_grow::tfl(&generated),
            None,
            &fixture_rule_renderer,
        )
        .unwrap();
    for file in [super::super::tests::CLAUDE, super::super::tests::CODEX] {
        let text = fixture.text(file);
        assert!(text.contains("Added shared rule."), "{file}: {text}");
        assert!(text.contains(&generated[0]), "{file}: {text}");
    }
    assert!(find_plan(&fixture.setup, &plan.id, false).is_err());
}

/// A change waiting since before an update carries a signature the new version
/// can't check. It still applies when the rules are as the person saw them,
/// and is still refused when its place in them changed.
#[test]
fn a_change_waiting_since_before_an_update_still_applies() {
    let before_the_update = |fixture: &Fixture, id: &str| {
        let path = fixture.setup.data.join(PLANS_FILE);
        let mut file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        file[id]["signature"] = "made by an earlier version".into();
        std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    };
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits.clone());
    before_the_update(&fixture, &plan.id);
    apply(&fixture, &plan).unwrap();
    assert!(fixture
        .text(super::super::tests::CODEX)
        .contains("Added shared rule."));

    let fixture = adopted_fixture();
    let plan = propose(&fixture, edits);
    before_the_update(&fixture, &plan.id);
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    // The line the new rule follows reads differently now.
    manifest.master.shared = manifest
        .master
        .shared
        .replace("Second rule.", "Another rule.");
    fixture.setup.save(&manifest).unwrap();
    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert_eq!(error, refusal::WAITING_PLAN_OUT_OF_DATE);
    // The same rules are known as such whichever version signed them.
    assert!(same_signature("0.24.0:ab12", "ab12") && same_signature("0.24.0:ab12", "0.25.0:ab12"));
    assert!(!same_signature("0.24.0:ab12", "0.24.0:cd34"));
}

#[test]
fn reloaded_plan_refuses_changed_shared_text() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    // The line the new rule follows reads differently now.
    manifest.master.shared = manifest
        .master
        .shared
        .replace("Second rule.", "Another rule.");
    fixture.setup.save(&manifest).unwrap();
    let fresh = Setup::new(fixture.setup.home.clone(), fixture.setup.data.clone());
    let error = fresh
        .apply_rule_plan(
            &plan.id,
            &crate::skill_grow::tfl(&[]),
            &fixture_rule_renderer,
        )
        .unwrap_err()
        .to_string();
    assert_eq!(error, refusal::WAITING_PLAN_OUT_OF_DATE);
}

#[test]
fn personal_plan_store_refuses_a_concurrent_write() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let first = propose(&fixture, edits.clone());
    let (old_plans, old_file) = load_plans(&fixture.setup).unwrap();
    // Another proposer, so the second is a plan of its own and not the
    // held one returned again.
    let second = propose_with_origin(&fixture, edits, Some("codex".into()), None);
    assert!(save_plans(&fixture.setup, &old_plans, &old_file).is_err());
    assert!(find_plan(&fixture.setup, &first.id, false).is_ok());
    assert!(find_plan(&fixture.setup, &second.id, false).is_ok());
}

fn check_personal_rule_batch_rollback() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let before = fixture.setup.load().unwrap().unwrap();
    let claude_before = fixture.text(super::super::tests::CLAUDE);
    let history_dir = fixture.setup.data.join(HISTORY_DIRECTORY);
    let history_files = || -> BTreeSet<_> {
        std::fs::read_dir(&history_dir)
            .into_iter()
            .flatten()
            .map(|entry| entry.unwrap().file_name())
            .collect()
    };
    let history_before = history_files();
    let concurrent = "Concurrent edit to the second tool file.\n".to_owned();
    let expected_concurrent = concurrent.clone();
    let codex_path = fixture.setup.home.join(super::super::tests::CODEX);
    let claude_path = fixture.setup.home.join(super::super::tests::CLAUDE);
    super::super::share_rules::at_rule_share_write(super::super::tests::CODEX, move || {
        let earlier = std::fs::read_to_string(claude_path).unwrap();
        assert!(earlier.contains("Added shared rule."));
        assert!(earlier.contains("Added Claude-only rule."));
        std::fs::write(codex_path, concurrent).unwrap();
    });

    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(error.contains("tool file changed"), "{error}");
    assert_eq!(fixture.text(super::super::tests::CLAUDE), claude_before);
    assert_eq!(
        fixture.text(super::super::tests::CODEX),
        expected_concurrent
    );

    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert_eq!(after.personal_rule_origins, before.personal_rule_origins);
    assert_eq!(after.personal_rule_history, before.personal_rule_history);
    assert!(after.personal_rule_journal.is_none());
    assert!(after.pending.is_empty());
    assert!(after.stages.is_empty());
    assert_eq!(
        history_files(),
        history_before,
        "failed batch should remove its uncommitted history files"
    );
}

#[test]
fn personal_rule_batch_rolls_back_earlier_tool_and_preserves_concurrent_second_write() {
    check_personal_rule_batch_rollback();
}

fn check_personal_rule_interrupted_recovery() {
    let fixture = adopted_fixture();
    super::super::tests::accept_local_rule_additions(&fixture, "An approved donor rule.\n");
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let before = fixture.setup.load().unwrap().unwrap();
    let claude_before = fixture.text(super::super::tests::CLAUDE);
    let codex_before = fixture.text(super::super::tests::CODEX);
    super::super::share_rules::at_rule_share_write(super::super::tests::CODEX, || {
        panic!("synthetic interruption after the first tool write");
    });
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = apply(&fixture, &plan);
    }));
    assert!(interrupted.is_err());
    let _lock = fixture.setup.lock().unwrap();
    let mut pending = fixture.setup.load().unwrap().unwrap();
    assert!(pending.rule_share.is_some());
    assert!(pending.personal_rule_journal.is_some());
    let root = fixture.setup.home_files().unwrap();
    fixture.setup.recover_pending(&root, &mut pending).unwrap();
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert_eq!(after.authored_rules, before.authored_rules);
    assert_eq!(after.personal_rule_history, before.personal_rule_history);
    assert!(after.personal_rule_journal.is_none());
    assert_eq!(fixture.text(super::super::tests::CLAUDE), claude_before);
    assert_eq!(fixture.text(super::super::tests::CODEX), codex_before);
}

#[test]
fn personal_rule_recovery_rolls_back_an_interrupted_multi_tool_write() {
    check_personal_rule_interrupted_recovery();
}

#[test]
fn personal_rule_final_checkpoint_failure_recovers_the_durable_journal() {
    let fixture = adopted_fixture();
    super::super::tests::accept_local_rule_additions(&fixture, "An approved donor rule.\n");
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let before = fixture.setup.load().unwrap().unwrap();
    let claude = fixture.text(super::super::tests::CLAUDE);
    let codex = fixture.text(super::super::tests::CODEX);
    super::super::share_rules::fail_next_rule_final_checkpoint();
    let error = apply(&fixture, &plan).unwrap_err();
    assert!(error.to_string().contains("not applied"), "{error:#}");
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(after.master.shared, before.master.shared);
    assert_eq!(after.master.overlays, before.master.overlays);
    assert_eq!(after.authored_rules, before.authored_rules);
    assert_eq!(after.personal_rule_history, before.personal_rule_history);
    assert!(after.rule_share.is_none());
    assert!(after.personal_rule_journal.is_none());
    assert!(after.pending.is_empty());
    assert_eq!(fixture.text(super::super::tests::CLAUDE), claude);
    assert_eq!(fixture.text(super::super::tests::CODEX), codex);
}

#[test]
fn personal_rule_post_checkpoint_error_reports_an_uncertain_committed_change() {
    let fixture = adopted_fixture();
    let addition = "An approved donor rule.\n";
    super::super::tests::accept_local_rule_additions(&fixture, addition);
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let before = fixture.setup.load().unwrap().unwrap();
    let original = text(&before.backup[Path::new(super::super::tests::CODEX)])
        .unwrap()
        .to_owned();
    super::super::share_rules::fail_after_next_rule_final_checkpoint();
    let error = apply(&fixture, &plan).unwrap_err();
    assert!(
        error.to_string().contains("may have been applied"),
        "{error:#}"
    );
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        after.personal_rule_history.len(),
        before.personal_rule_history.len() + 1
    );
    assert_ne!(after.master.shared, before.master.shared);
    assert!(after.rule_share.is_none());
    assert!(after.personal_rule_journal.is_none());
    assert!(after.pending.is_empty());
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    assert_eq!(
        fixture.text(super::super::tests::CODEX),
        format!("{original}{addition}")
    );
}

#[test]
fn unmanaged_personal_rule_checkpoint_failures_preserve_a_clear_outcome() {
    for after_save in [false, true] {
        let fixture = adopted_fixture();
        let before = fixture.setup.load().unwrap().unwrap();
        let plan = propose(
            &fixture,
            vec![PersonalRuleEdit {
                layer: PersonalRuleLayer::Tool {
                    tool: "geminicli".into(),
                },
                text: "A saved but unmanaged tool rule.\n".into(),
                remove: false,
            }],
        );
        assert!(plan.unmanaged_tools.contains(&"geminicli".to_owned()));
        if after_save {
            super::super::share_rules::fail_after_next_rule_final_checkpoint();
        } else {
            super::super::share_rules::fail_next_rule_final_checkpoint();
        }
        let error = apply(&fixture, &plan).unwrap_err();
        let after = fixture.setup.load().unwrap().unwrap();
        assert!(after.personal_rule_journal.is_none());
        assert!(after.pending.is_empty());
        if after_save {
            assert!(
                error.to_string().contains("may have been applied"),
                "{error:#}"
            );
            assert_eq!(
                after.master.overlays["geminicli"],
                "A saved but unmanaged tool rule.\n"
            );
            assert_eq!(
                after.personal_rule_history.len(),
                before.personal_rule_history.len() + 2
            );
        } else {
            assert!(error.to_string().contains("not applied"), "{error:#}");
            assert_eq!(after.master.overlays, before.master.overlays);
            assert_eq!(after.personal_rule_history, before.personal_rule_history);
        }
    }
}

#[test]
fn personal_rule_history_restore_applies_as_one_new_history_entry() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let first_plan = propose(&fixture, edits);
    apply(&fixture, &first_plan).unwrap();
    let changed = fixture.setup.load().unwrap().unwrap();
    let history = changed.personal_rule_history.clone();
    let baseline = read_version(&fixture.setup, &changed, &history[0]).unwrap();
    let restore_plan = propose_with_origin(
        &fixture,
        restore_edits(&changed, &baseline).unwrap(),
        None,
        Some(baseline.clone()),
    );

    assert_eq!(restore_plan.changes.len(), 2);
    let restored = apply(&fixture, &restore_plan).unwrap();
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(restored.summary.cause, "restore");
    assert_eq!(after.personal_rule_history.len(), history.len() + 1);
    assert_eq!(
        after.master.shared,
        baseline
            .rules
            .iter()
            .find(|rule| rule.layer == PersonalRuleLayer::Shared)
            .unwrap()
            .text
    );
    assert_eq!(
        after.master.overlays[CLAUDE_RULES],
        baseline
            .rules
            .iter()
            .find(|rule| {
                rule.layer
                    == (PersonalRuleLayer::Tool {
                        tool: CLAUDE_RULES.into(),
                    })
            })
            .unwrap()
            .text
    );
    let new_entry = read_version(
        &fixture.setup,
        &after,
        after.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    assert_eq!(new_entry.summary.id, restored.summary.id);
    assert_eq!(new_entry.summary.cause, "restore");
}

#[test]
fn ux_skill_56_first_bring_in_shares_portable_claude_rules_and_undo_keeps_them_claude_only() {
    let fixture = Fixture::new();
    std::fs::create_dir_all(fixture.setup.home.join(".gemini")).unwrap();
    fixture.write(
        ".gemini/GEMINI.md",
        "# Shared\n\nOne rule.\nSecond rule.\nGemini only.\n",
    );
    fixture.write(
        CLAUDE,
        "@~/.agents/AGENTS.md\nPortable personal rule.\nUse Claude Code's plan mode.\n",
    );

    let preview = fixture
        .setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    let mut preview_adoption = fixture.setup.discover_for_adoption(None).unwrap();
    let notes =
        apply_brought_in_rule_defaults(&mut preview_adoption, None, &fixture.setup.home).unwrap();
    assert!(preview_adoption.shared.contains("Portable personal rule."));
    assert!(preview_adoption.overlays[CLAUDE_RULES].contains("Use Claude Code's plan mode."));
    assert!(notes.moved());
    assert!(
        preview
            .notes
            .iter()
            .any(|note| note.contains("name a tool")),
        "{preview:?}"
    );

    let adopted = fixture
        .setup
        .adopt_using(
            &preview.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    assert!(adopted.blocked.is_empty(), "{adopted:?}");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.shared.contains("Portable personal rule."));
    assert!(!manifest.master.overlays[CLAUDE_RULES].contains("Portable personal rule."));
    assert!(manifest.master.overlays[CLAUDE_RULES].contains("Use Claude Code's plan mode."));
    assert!(fixture.text(CODEX).contains("Portable personal rule."));
    assert!(fixture
        .text(".gemini/GEMINI.md")
        .contains("Portable personal rule."));
    // Each rule says which tool's rules file it came from, before and after
    // the move, so an Undo keeps saying it.
    let from = |tool: &str| Some(format!("{tool} rules file"));
    assert_eq!(
        set_by(
            &manifest,
            &PersonalRuleLayer::Shared,
            "Portable personal rule."
        ),
        from("Claude Code")
    );
    let claude = PersonalRuleLayer::Tool {
        tool: CLAUDE_RULES.into(),
    };
    assert_eq!(
        set_by(&manifest, &claude, "Use Claude Code's plan mode."),
        from("Claude Code")
    );
    let before_move = read_version(
        &fixture.setup,
        &manifest,
        &manifest.personal_rule_history[0],
    )
    .unwrap();
    let moved = before_move
        .rules
        .iter()
        .filter(|rule| rule.layer == claude)
        .flat_map(|rule| rule.text.lines().zip(&rule.origins))
        .find(|(line, _)| *line == "Portable personal rule.")
        .and_then(|(_, origin)| origin.clone()?.proposer);
    assert_eq!(moved, from("Claude Code"));

    let baseline_id = manifest.personal_rule_history[0].clone();
    assert_eq!(
        fixture.setup.status().unwrap().bring_in_undo_id.as_deref(),
        Some(baseline_id.as_str())
    );
    let undone = perform_bring_in_undo(
        &fixture.setup,
        &baseline_id,
        &crate::skill_grow::ToolFileLines::nothing_generated(),
        &fixture_rule_renderer,
    )
    .unwrap();
    assert_eq!(undone.summary.cause, "restore");
    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let undone = fixture.setup.load().unwrap().unwrap();
    assert!(fixture.setup.status().unwrap().bring_in_undo_id.is_none());
    assert!(!undone.master.shared.contains("Portable personal rule."));
    assert!(undone.master.overlays[CLAUDE_RULES].contains("Portable personal rule."));
    assert!(fixture.text(CLAUDE).contains("Portable personal rule."));
    assert!(!fixture.text(CODEX).contains("Portable personal rule."));
    assert!(!fixture
        .text(".gemini/GEMINI.md")
        .contains("Portable personal rule."));
    assert!(perform_bring_in_undo(
        &fixture.setup,
        &baseline_id,
        &crate::skill_grow::ToolFileLines::nothing_generated(),
        &fixture_rule_renderer,
    )
    .is_err());
}

#[test]
fn ux_skill_56_sync_drops_only_tool_lines_that_repeat_shared_rules_and_can_undo() {
    let fixture = adopted_fixture();
    // The repeated line sits under the same heading as the shared one: a
    // line under another heading, or under none, is not a repeat.
    let shared_edit = PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: format!(
            "{}# Formatting\n\nA prose explanation.\n\n```text\nExample only.\n```\n",
            fixture.setup.load().unwrap().unwrap().master.shared
        ),
        remove: false,
    };
    let shared_plan = propose(&fixture, vec![shared_edit]);
    apply(&fixture, &shared_plan).unwrap();
    let edit = PersonalRuleEdit {
        layer: PersonalRuleLayer::Tool {
            tool: CLAUDE_RULES.into(),
        },
        text: "# Shared\n*   One   rule.  \n\nKeep this local.\n# Formatting\nA prose explanation.\n```text\nExample only.\n```\n".into(),
        remove: false,
    };
    let plan = propose(&fixture, vec![edit]);
    apply(&fixture, &plan).unwrap();
    let before_sync = fixture.setup.load().unwrap().unwrap();
    let previous_id = before_sync.personal_rule_history.last().unwrap().clone();
    let kept_duplicate_keys = before_sync
        .kept_shared_duplicates
        .get(CLAUDE_RULES)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        rulesync_layers::remove_repeated_shared_lines(
            &before_sync.master.overlays[CLAUDE_RULES],
            &before_sync.master.shared,
            &rulesync_layers::RepeatOwner::tool(CLAUDE_RULES),
            &kept_duplicate_keys,
        )
        .unwrap(),
        "# Shared\n\nKeep this local.\n# Formatting\nA prose explanation.\n```text\nExample only.\n```\n",
        "shared={:?}, overlay={:?}",
        before_sync.master.shared,
        before_sync.master.overlays[CLAUDE_RULES]
    );

    let synced = fixture.sync_generated(&[]);
    assert!(synced.blocked.is_empty(), "{synced:?}");
    let cleaned = fixture.setup.load().unwrap().unwrap();
    let own_after_cleanup =
        "# Shared\n\nKeep this local.\n# Formatting\nA prose explanation.\n```text\nExample only.\n```\n";
    assert_eq!(cleaned.master.overlays[CLAUDE_RULES], own_after_cleanup);
    assert!(fixture.text(CLAUDE).contains("Keep this local."));
    assert_eq!(fixture.text(CLAUDE).matches("One rule.").count(), 1);
    assert_eq!(
        cleaned.personal_rule_history.len(),
        before_sync.personal_rule_history.len() + 1
    );
    let saved_previous = read_version(&fixture.setup, &cleaned, &previous_id).unwrap();
    assert!(saved_previous.rules.iter().any(|rule| {
        rule.layer
            == (PersonalRuleLayer::Tool {
                tool: CLAUDE_RULES.into(),
            })
            && rule.text
                == "# Shared\n*   One   rule.  \n\nKeep this local.\n# Formatting\nA prose explanation.\n```text\nExample only.\n```\n"
    }));

    let restore = propose_with_origin(
        &fixture,
        restore_edits(&cleaned, &saved_previous).unwrap(),
        None,
        Some(saved_previous),
    );
    apply(&fixture, &restore).unwrap();
    assert_eq!(
        fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES],
        "# Shared\n*   One   rule.  \n\nKeep this local.\n# Formatting\nA prose explanation.\n```text\nExample only.\n```\n"
    );
    assert!(fixture.text(CLAUDE).contains("*   One   rule."));
    let after_undo_sync = fixture.sync_generated(&[]);
    assert!(after_undo_sync.blocked.is_empty(), "{after_undo_sync:?}");
    assert_eq!(
        fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES],
        "# Shared\n*   One   rule.  \n\nKeep this local.\n# Formatting\nA prose explanation.\n```text\nExample only.\n```\n",
        "sync must respect the one-step Undo"
    );
    assert!(fixture.text(CLAUDE).contains("*   One   rule."));
    let next_sync = fixture.sync_generated(&[]);
    assert!(next_sync.blocked.is_empty(), "{next_sync:?}");
    assert!(fixture.text(CLAUDE).contains("*   One   rule."));

    let changed = fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES]
        .replace("Keep this local.", "Keep this local too.");
    apply(
        &fixture,
        &propose(
            &fixture,
            vec![PersonalRuleEdit {
                layer: PersonalRuleLayer::Tool {
                    tool: CLAUDE_RULES.into(),
                },
                text: changed,
                remove: false,
            }],
        ),
    )
    .unwrap();
    fixture.sync_generated(&[]);
    assert!(
        fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES]
            .contains("*   One   rule.")
    );

    let shared = format!(
        "{}Another shared rule.\n",
        fixture.setup.load().unwrap().unwrap().master.shared
    );
    apply(
        &fixture,
        &propose(
            &fixture,
            vec![PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: shared,
                remove: false,
            }],
        ),
    )
    .unwrap();
    fixture.sync_generated(&[]);
    assert!(
        fixture.setup.load().unwrap().unwrap().master.overlays[CLAUDE_RULES]
            .contains("*   One   rule.")
    );
}

/// Restore left the Codex file as the person wrote it. A rule saved for Codex
/// afterwards never replaces that file: Bring in asks to settle the two.
#[test]
fn a_rule_saved_after_restore_never_replaces_a_file_restore_left() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();
    let edited = fixture
        .text(CODEX)
        .replace("Codex only.", "Rewritten in Codex.");
    fixture.write(CODEX, &edited);
    fixture.sync_generated(&[]);
    let restored = fixture.setup.restore().unwrap();
    assert_eq!(restored.left_as_edited.len(), 1, "{restored:?}");

    let edit = |text: &str| PersonalRuleEdit {
        layer: PersonalRuleLayer::Tool {
            tool: "codexcli".into(),
        },
        text: text.into(),
        remove: false,
    };
    let plan = propose(&fixture, vec![edit("Saved later.\n")]);
    apply(&fixture, &plan).unwrap();
    let existing = fixture.setup.adoptable_manifest().unwrap();
    let Err(refused) = fixture.setup.discover_for_adoption(existing.as_ref()) else {
        panic!("Bring in must not choose between the two");
    };
    let refused = refused.to_string();
    assert!(refused.starts_with("Codex: "), "{refused}");
    assert!(refused.contains("Reconcile them"), "{refused}");
    assert_eq!(fixture.text(CODEX), edited);

    // The step it names works.
    let plan = propose(&fixture, vec![edit("")]);
    apply(&fixture, &plan).unwrap();
    fixture.adopt_from_plan();
    assert!(fixture.text(CODEX).contains("Rewritten in Codex."));
}

#[test]
fn personal_master_survives_setup_restore_and_reenrolls_a_tool_from_its_saved_overlay() {
    let fixture = Fixture::new();
    fixture.adopt_from_plan();

    fixture.setup.restore().unwrap();
    std::fs::remove_dir_all(fixture.setup.home.join(".claude")).unwrap();
    std::fs::remove_dir_all(fixture.setup.home.join(".codex")).unwrap();

    let shared_before = fixture.setup.load().unwrap().unwrap().master.shared;
    let shared_after = format!("{shared_before}Personal shared addition.\n");
    let gemini_overlay = "Personal Gemini-only addition.\n".to_owned();
    let edits = vec![
        PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: shared_after.clone(),
            remove: false,
        },
        PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "geminicli".into(),
            },
            text: gemini_overlay.clone(),
            remove: false,
        },
    ];
    let plan = propose(&fixture, edits);
    assert!(plan.unmanaged_tools.contains(&"geminicli".to_owned()));
    apply(&fixture, &plan).unwrap();
    let personal = fixture.setup.load().unwrap().unwrap();
    assert_eq!(personal.master.shared, shared_after);
    assert_eq!(personal.master.overlays["geminicli"], gemini_overlay);
    assert!(!personal.master.enrolls_target("geminicli"));
    assert!(personal.master.unenrolled_overlays.contains("geminicli"));
    assert_eq!(personal.personal_rule_history.len(), 2);

    // Restore setup again with no enrolled tool. The personal store and its
    // baseline/change history remain the authority for a later adoption.
    fixture.setup.restore().unwrap();
    let restored = fixture.setup.load().unwrap().unwrap();
    assert_eq!(restored.master.shared, shared_after);
    assert_eq!(restored.master.overlays["geminicli"], gemini_overlay);
    assert_eq!(
        restored.personal_rule_history,
        personal.personal_rule_history
    );
    assert!(restored.master.unenrolled_overlays.contains("geminicli"));
    let retained_change = read_version(
        &fixture.setup,
        &restored,
        restored.personal_rule_history.last().unwrap(),
    )
    .unwrap();
    assert_eq!(retained_change.summary.cause, "change");

    std::fs::create_dir_all(fixture.setup.home.join(".gemini")).unwrap();
    let gemini_file = restored
        .master
        .rule_text("geminicli", &[], &fixture.setup.home)
        .unwrap();
    fixture.write(".gemini/GEMINI.md", &gemini_file);
    let adoption = fixture
        .setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    fixture
        .setup
        .adopt_using(
            &adoption.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();

    let adopted = fixture.setup.load().unwrap().unwrap();
    assert!(adopted.adopted);
    assert_eq!(adopted.master.shared, shared_after);
    assert_eq!(adopted.master.overlays["geminicli"], gemini_overlay);
    assert!(!adopted.master.unenrolled_overlays.contains("geminicli"));
    assert!(adopted.master.enrolls_target("geminicli"));
    assert!(adopted.active_deliveries().any(|(_, delivery)| matches!(
        &delivery.kind,
        Kind::Rule { target, .. } if target == "geminicli"
    )));
    assert_eq!(
        adopted.personal_rule_history,
        personal.personal_rule_history
    );
}

#[test]
fn confirmed_personal_tool_rule_survives_setup_restore() {
    let fixture = adopted_fixture();
    let before = fixture.setup.load().unwrap().unwrap();
    let old_overlay = before.master.overlays[CLAUDE_RULES].clone();
    let next_overlay = format!("{old_overlay}Confirmed tool-only addition.\n");
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: CLAUDE_RULES.into(),
            },
            text: next_overlay.clone(),
            remove: false,
        }],
    );
    apply(&fixture, &plan).unwrap();
    let confirmed = fixture.setup.load().unwrap().unwrap();
    assert_eq!(confirmed.personal_rule_history.len(), 2);

    let report = fixture.setup.restore().unwrap();
    assert!(report.blocked.is_empty(), "{report:?}");
    let restored = fixture.setup.load().unwrap().unwrap();
    assert_eq!(restored.master.overlays[CLAUDE_RULES], next_overlay);
    assert_eq!(
        restored.personal_rule_history,
        confirmed.personal_rule_history
    );
    assert!(restored.master.unenrolled_overlays.contains(CLAUDE_RULES));
    assert!(restored.personal_rule_journal.is_none());
}

#[test]
fn an_ai_proposed_rule_change_waits_in_the_app_and_keep_as_is_drops_it() {
    let fixture = adopted_fixture();
    let master = fixture.setup.load().unwrap().unwrap().master;
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: format!("{}Reply in the language I write in.\n", master.shared),
            remove: false,
        }],
    );
    // The person sees it in the app's review list, for about a day.
    assert!(pending_page_plans(&fixture.setup)
        .unwrap()
        .iter()
        .any(|waiting| waiting.id == plan.id));
    assert!(plan.expires_at - chrono::Utc::now().timestamp() > 23 * 60 * 60);
    // "Keep as is" drops the plan and writes nothing.
    let before = std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap();
    fixture
        .setup
        .decline_page_plan(&plan.id, &PageRuleSnapshot::default())
        .unwrap();
    assert!(!pending_page_plans(&fixture.setup)
        .unwrap()
        .iter()
        .any(|waiting| waiting.id == plan.id));
    assert_eq!(
        std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap(),
        before
    );
    assert!(apply(&fixture, &plan).is_err());
}

#[test]
fn ux_skill_36_a_local_ai_plan_keeps_its_day_and_is_no_web_suggestion() {
    let fixture = adopted_fixture();
    let shared = PersonalRuleLayer::Shared;
    let current = show_for_setup(&fixture.setup, &shared).unwrap();
    assert_eq!(current.last_suggestion, None);
    let expected = format!("{:x}", Sha256::digest(current.text.as_bytes()));
    assert_eq!(current.version, expected[..16]);
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: shared.clone(),
            text: format!("{}Reply in the language I write in.\n", current.text),
            remove: false,
        }],
    );
    let left = plan.expires_at - chrono::Utc::now().timestamp();
    assert!(left > 23 * 60 * 60 && left <= 24 * 60 * 60, "{left}");
    let waiting = show_for_setup(&fixture.setup, &shared).unwrap();
    assert_eq!(waiting.last_suggestion, None);
    assert_eq!(waiting.version, current.version);
    decline_and_settle(&fixture.setup, &plan.id).unwrap();
    assert!(pending_page_plans(&fixture.setup).unwrap().is_empty());
    assert_eq!(
        show_for_setup(&fixture.setup, &shared)
            .unwrap()
            .last_suggestion,
        None
    );
}

#[test]
fn ux_skill_36_propose_apply_and_version_work_with_only_codex() {
    use super::super::tests::CODEX;

    let fixture = Fixture::plain();
    std::fs::create_dir(fixture.setup.home.join(".codex")).unwrap();
    fixture.write(CODEX, "Check the original receipt.\n");
    fixture.adopt_from_plan();
    let shared = PersonalRuleLayer::Shared;
    let before = show_for_setup(&fixture.setup, &shared).unwrap();
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: shared.clone(),
            text: format!("{}Read the source first.\n", before.text),
            remove: false,
        }],
    );
    apply(&fixture, &plan).unwrap();
    let after = show_for_setup(&fixture.setup, &shared).unwrap();
    assert_eq!(after.last_suggestion, None);
    assert_ne!(after.version, before.version);
    assert!(after.text.contains("Read the source first."));
    assert!(fixture.text(CODEX).contains("Read the source first."));
    assert!(!fixture.setup.home.join(".claude").exists());
}

#[test]
fn rules_overview_lists_shared_rules_and_each_tools_own_lines() {
    let fixture = adopted_fixture();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    manifest
        .master
        .overlays
        .insert("claudecode".into(), "\n- Claude only line.\n".into());
    manifest.master.overlays.insert(
        "codexcli".into(),
        "<!-- Generated from somewhere. -->\n\n".into(),
    );
    manifest.master.overlays.remove("cursor");
    let overview = rules_overview(&manifest, &fixture.setup.home);
    assert_eq!(overview.shared, manifest.master.shared);
    assert!(overview.shared.contains("One rule."), "{}", overview.shared);
    let tools: Vec<_> = overview
        .tools
        .iter()
        .map(|tool| tool.tool.as_str())
        .collect();
    assert!(tools.contains(&"claude-code"), "{tools:?}");
    assert!(
        !tools.contains(&"codex"),
        "a generated comment is not a rule: {tools:?}"
    );
    let claude = overview
        .tools
        .iter()
        .find(|tool| tool.tool == "claude-code")
        .unwrap();
    assert_eq!(claude.text, "\n- Claude only line.\n");
}

/// Each tile of the overview says who set it: the newest known line of its
/// group, or of the tool's own lines. A group with no known line says nothing.
#[test]
fn rules_overview_says_who_set_each_tile() {
    let fixture = adopted_fixture();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let origin = |proposer: Option<&str>, time: i64, layer: &PersonalRuleLayer| {
        Some(PersonalRuleOrigin {
            author: Some("person".into()),
            proposer: proposer.map(Into::into),
            confirmer: Some("person".into()),
            layer: layer.clone(),
            time: Some(time),
            pages: Vec::new(),
            kept_shared: false,
        })
    };
    let shared = "- One.\n- Two.\n\n## Git\n\n- Rebase.\n\n## Docs\n\n- Short.\n";
    let layer = PersonalRuleLayer::Shared;
    manifest.master.shared = shared.into();
    let claude = PersonalRuleLayer::Tool {
        tool: "claudecode".into(),
    };
    let own = "- Claude only line.\n";
    manifest
        .master
        .overlays
        .insert("claudecode".into(), own.into());
    manifest.personal_rule_origins = vec![
        PersonalRuleLayerOrigins {
            layer: layer.clone(),
            content_digest: personal_rule_content_digest(&layer, shared).unwrap(),
            lines: vec![
                origin(None, 100, &layer),
                origin(None, 300, &layer),
                None,
                None,
                None,
                origin(Some("claude-code"), 200, &layer),
                None,
                None,
                None,
                None,
            ],
        },
        PersonalRuleLayerOrigins {
            layer: claude.clone(),
            content_digest: personal_rule_content_digest(&claude, own).unwrap(),
            lines: vec![origin(None, 50, &claude)],
        },
    ];
    let overview = rules_overview(&manifest, &fixture.setup.home);
    let groups: Vec<_> = overview
        .shared_origins
        .iter()
        .map(|group| {
            (
                group.heading.as_deref(),
                group.origin.proposer.as_deref(),
                group.origin.time,
            )
        })
        .collect();
    assert_eq!(
        groups,
        [
            (None, None, Some(300)),
            (Some("Git"), Some("claude-code"), Some(200))
        ]
    );
    let tool = overview
        .tools
        .iter()
        .find(|tool| tool.tool == "claude-code")
        .unwrap();
    assert_eq!(
        tool.origin.as_ref().and_then(|origin| origin.time),
        Some(50)
    );
}

#[test]
fn readable_lines_ignore_generated_comments() {
    assert!(!has_readable_lines("<!-- a -->\n\n<!-- b -->\n"));
    assert!(!has_readable_lines("  \n"));
    assert!(has_readable_lines("<!-- a -->\n- Keep this.\n"));
    assert!(!has_readable_lines("<!-- unclosed"));
}

const PR_PROOF: &str = "When: Before opening a pull request\n\nShow the evidence.\n";

fn read_when_needed_edit(name: &str, text: &str) -> PersonalRuleEdit {
    PersonalRuleEdit {
        layer: PersonalRuleLayer::ReadWhenNeeded { name: name.into() },
        text: text.into(),
        remove: false,
    }
}

fn read_when_needed_removal(name: &str) -> PersonalRuleEdit {
    PersonalRuleEdit {
        remove: true,
        text: String::new(),
        ..read_when_needed_edit(name, "")
    }
}

fn body_file(fixture: &Fixture, name: &str) -> PathBuf {
    fixture
        .setup
        .home
        .join(wenlan_core::rulesync_personal::read_when_needed_path(name))
}

fn pointer_line(fixture: &Fixture, name: &str, when: &str) -> String {
    wenlan_core::rulesync_personal::read_when_needed_pointer(when, &body_file(fixture, name))
}

#[test]
fn read_when_needed_plan_adds_edits_and_removes_an_item_with_history_and_restore() {
    use super::super::tests::{CLAUDE, CODEX};

    let fixture = adopted_fixture();
    let body = body_file(&fixture, "pr-proof");
    let pointer = pointer_line(&fixture, "pr-proof", "Before opening a pull request");

    let plan = propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]);
    assert_eq!(plan.changes.len(), 1);
    assert_eq!(plan.changes[0].after, PR_PROOF);
    assert_eq!(plan.changes[0].affected_tools, ["claudecode", "codexcli"]);
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    assert!(!body.exists(), "a proposal writes nothing");
    apply(&fixture, &plan).unwrap();
    assert_eq!(
        std::fs::read_to_string(&body).unwrap(),
        "<!-- managed by Wenlan: edit on the Rules page -->\n\nShow the evidence.\n"
    );
    for path in [CLAUDE, CODEX] {
        let text = fixture.text(path);
        assert_eq!(text.matches(&pointer).count(), 1, "{text}");
        assert_eq!(text.matches("## Read when needed").count(), 1, "{text}");
    }
    let added = fixture.setup.load().unwrap().unwrap();
    assert!(added
        .delivered
        .contains_key(Path::new(".wenlan/rules/pr-proof.md")));
    let shown = show_layer(
        &added,
        &fixture.setup.home,
        &PersonalRuleLayer::ReadWhenNeeded {
            name: "pr-proof".into(),
        },
    )
    .unwrap();
    assert_eq!(shown.text, PR_PROOF);
    let overview = rules_overview(&added, &fixture.setup.home);
    assert_eq!(overview.read_when_needed.len(), 1);
    assert_eq!(
        overview.read_when_needed[0].path,
        body.display().to_string()
    );
    assert!(!overview.read_when_needed[0].body.is_empty());
    assert!(PR_PROOF.contains(&overview.read_when_needed[0].body));
    // The generated pointer section is not the person's own tool text.
    assert!(!overview
        .tools
        .iter()
        .any(|tool| tool.text.contains("pr-proof")));
    let after_add = added.personal_rule_history.clone();

    // An edit changes the pointer and the body together.
    let edited = "When: Before merging\nOnly: codexcli\n\nRead the merge rules.\n";
    let plan = propose(&fixture, vec![read_when_needed_edit("pr-proof", edited)]);
    assert_eq!(plan.changes[0].affected_tools, ["codexcli"]);
    apply(&fixture, &plan).unwrap();
    assert!(std::fs::read_to_string(&body)
        .unwrap()
        .ends_with("\n\nRead the merge rules.\n"));
    let edited_pointer = pointer_line(&fixture, "pr-proof", "Before merging");
    assert!(fixture.text(CODEX).contains(&edited_pointer));
    assert!(!fixture.text(CODEX).contains(&pointer));
    assert!(!fixture.text(CLAUDE).contains("Read when needed"));
    assert!(!fixture.text(CLAUDE).contains(&pointer));

    // Restoring the version before the item removes it as one unit.
    let manifest = fixture.setup.load().unwrap().unwrap();
    let baseline = read_version(&fixture.setup, &manifest, &after_add[0]).unwrap();
    assert!(baseline
        .rules
        .iter()
        .all(|rule| !matches!(rule.layer, PersonalRuleLayer::ReadWhenNeeded { .. })));
    let plan = propose_with_origin(
        &fixture,
        restore_edits(&manifest, &baseline).unwrap(),
        None,
        Some(baseline),
    );
    assert!(plan.changes.iter().all(|change| change.after.is_empty()));
    apply(&fixture, &plan).unwrap();
    assert!(!body.exists());
    let removed = fixture.setup.load().unwrap().unwrap();
    assert!(removed.master.read_when_needed.is_empty());
    assert!(!removed
        .delivered
        .contains_key(Path::new(".wenlan/rules/pr-proof.md")));
    for path in [CLAUDE, CODEX] {
        assert!(!fixture.text(path).contains("Read when needed"));
    }

    // Restoring the version that had it brings the body and pointers back.
    let with_item = read_version(&fixture.setup, &removed, &after_add[1]).unwrap();
    let plan = propose_with_origin(
        &fixture,
        restore_edits(&removed, &with_item).unwrap(),
        None,
        Some(with_item),
    );
    apply(&fixture, &plan).unwrap();
    assert!(body.exists());
    assert!(fixture.text(CLAUDE).contains(&pointer));

    // An explicit removal drops the body after the pointers.
    let plan = propose(&fixture, vec![read_when_needed_removal("pr-proof")]);
    assert_eq!(plan.changes[0].after, "");
    apply(&fixture, &plan).unwrap();
    assert!(!body.exists());
    assert!(!fixture.text(CLAUDE).contains("Read when needed"));
    let last = fixture.setup.load().unwrap().unwrap();
    assert!(last.master.read_when_needed.is_empty());
    assert!(last
        .personal_rule_origins
        .iter()
        .all(|record| !matches!(record.layer, PersonalRuleLayer::ReadWhenNeeded { .. })));
}

#[test]
fn read_when_needed_for_one_tool_reaches_only_that_tool() {
    use super::super::tests::{CLAUDE, CODEX};

    let fixture = adopted_fixture();
    let claude_before = fixture.text(CLAUDE);
    let plan = propose(
        &fixture,
        vec![read_when_needed_edit(
            "codex-notes",
            "When: Before editing Codex config\nOnly: codexcli\n\nUse the config schema.\n",
        )],
    );
    assert_eq!(plan.changes[0].affected_tools, ["codexcli"]);
    apply(&fixture, &plan).unwrap();
    assert!(body_file(&fixture, "codex-notes").exists());
    assert!(fixture.text(CODEX).contains(&pointer_line(
        &fixture,
        "codex-notes",
        "Before editing Codex config"
    )));
    assert_eq!(fixture.text(CLAUDE), claude_before);
}

#[test]
fn read_when_needed_waits_for_a_tool_to_be_enrolled() {
    let fixture = Fixture::plain();
    fixture.adopt_from_plan();
    let plan = propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]);
    assert!(plan.changes[0].affected_tools.is_empty());
    apply(&fixture, &plan).unwrap();
    fixture.sync_generated(&[]);
    assert!(!fixture.setup.home.join(".wenlan").exists());
    assert!(!fixture.setup.home.join(".codex").exists());
    assert!(!fixture.setup.home.join(".claude").exists());
    assert!(!body_file(&fixture, "pr-proof").exists());

    // Only Codex is installed: only its rule file points to the body.
    std::fs::create_dir(fixture.setup.home.join(".codex")).unwrap();
    fixture.adopt_from_plan();
    let report = fixture.sync_generated(&[]);
    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(body_file(&fixture, "pr-proof").exists());
    assert!(fixture.text(".codex/AGENTS.md").contains(&pointer_line(
        &fixture,
        "pr-proof",
        "Before opening a pull request"
    )));
    assert!(!fixture.setup.home.join(".claude").exists());
}

#[test]
fn read_when_needed_never_replaces_a_file_wenlan_did_not_deliver() {
    use super::super::tests::CLAUDE;

    let fixture = adopted_fixture();
    let body = body_file(&fixture, "pr-proof");
    std::fs::create_dir_all(body.parent().unwrap()).unwrap();
    std::fs::write(&body, "Not Wenlan's.\n").unwrap();
    let claude_before = fixture.text(CLAUDE);

    let plan = propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]);
    assert!(
        plan.blocked_tools
            .iter()
            .any(|reason| reason.contains("pr-proof.md") && reason.contains("did not deliver")),
        "{plan:?}"
    );
    let error = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(
        error.contains(&plan.blocked_tools[0]),
        "the refusal says what is held and why: {error}"
    );
    assert_eq!(std::fs::read_to_string(&body).unwrap(), "Not Wenlan's.\n");
    assert_eq!(fixture.text(CLAUDE), claude_before);
    assert!(fixture
        .setup
        .load()
        .unwrap()
        .unwrap()
        .master
        .read_when_needed
        .is_empty());
}

#[test]
fn read_when_needed_round_trips_a_tool_edit_without_duplicating_pointers() {
    use super::super::tests::{accept_local_rule_file, CODEX};

    let fixture = adopted_fixture();
    apply(
        &fixture,
        &propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]),
    )
    .unwrap();
    let pointer = pointer_line(&fixture, "pr-proof", "Before opening a pull request");
    let addition = "A rule written in the tool.\n";
    let delivered = fixture.text(CODEX);
    let edited = delivered.replacen("Codex only.\n", &format!("Codex only.\n{addition}"), 1);
    assert_ne!(edited, delivered);
    accept_local_rule_file(&fixture, &edited);

    // Folding the accepted edit into the person's own layer must not take the
    // generated pointer section along.
    let manifest = fixture.setup.load().unwrap().unwrap();
    let master = materialize_confirmed_tool_overrides(&manifest, &fixture.setup.home);
    assert!(master.overrides.is_empty());
    assert_eq!(
        master.overlays["codexcli"],
        format!("Codex only.\n{addition}")
    );
    for text in std::iter::once(&master.shared).chain(master.overlays.values()) {
        assert!(!text.contains("Read when needed"), "{text}");
        assert!(!text.contains(&pointer), "{text}");
    }
    let first = fixture.text(CODEX);
    assert_eq!(first, edited);
    assert_eq!(first.matches(&pointer).count(), 1, "{first}");
    assert_eq!(first.matches(addition).count(), 1, "{first}");
    let second = fixture.sync_with("");
    assert!(second.written.is_empty(), "{second:?}");
    assert_eq!(fixture.text(CODEX), first);
}

#[test]
fn read_when_needed_is_not_offered_to_a_team_share() {
    use super::super::tests::{CLAUDE, CODEX};

    let fixture = Fixture::new();
    fixture.write(CLAUDE, "@~/.agents/AGENTS.md\nClaude only.\nCommon rule.\n");
    fixture.write(
        CODEX,
        &format!(
            "{}Codex only.\nCommon rule.\n",
            "# Shared\n\nOne rule.\nSecond rule.\n"
        ),
    );
    fixture.adopt_from_plan();
    apply(
        &fixture,
        &propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]),
    )
    .unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    let root = fixture.setup.home_files().unwrap();
    let enrolled: Vec<_> = PERSONAL_TARGETS
        .iter()
        .filter(|target| manifest.master.overlays.contains_key(target.id))
        .collect();
    let (shares, _) = super::super::share_rules::plan(&root, &manifest, &enrolled, &[]).unwrap();
    assert!(
        shares.lines.iter().any(|rule| rule.line == "Common rule."),
        "the control offers the common line: {:?}",
        shares.lines
    );
    // Both tool files carry the same pointer, so only the pointer's origin
    // keeps it out of the offer.
    let pointer = pointer_line(&fixture, "pr-proof", "Before opening a pull request");
    assert!(fixture.text(CLAUDE).contains(&pointer) && fixture.text(CODEX).contains(&pointer));
    let offered: Vec<_> = shares
        .lines
        .iter()
        .map(|rule| rule.line.as_str())
        .chain(shares.stays.iter().filter_map(|stay| stay.line.as_deref()))
        .collect();
    for line in offered {
        assert!(
            !line.contains("Read when needed")
                && !line.contains("pr-proof")
                && !line.contains("Show the evidence"),
            "{line}"
        );
    }
}

fn delivered_body(fixture: &Fixture) -> PathBuf {
    apply(
        fixture,
        &propose(fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]),
    )
    .unwrap();
    body_file(fixture, "pr-proof")
}

fn body_card(fixture: &Fixture, body: &Path) -> wenlan_types::rulesync::PullbackCard {
    let report = fixture.sync_with("");
    super::super::tests::pullback_file(
        &report,
        &body
            .strip_prefix(&fixture.setup.home)
            .unwrap()
            .display()
            .to_string(),
    )
}

#[test]
fn an_edited_body_file_waits_for_the_person_and_accepting_stores_it() {
    use super::super::tests::review_file;
    use wenlan_types::rulesync::PullbackAction;

    let fixture = adopted_fixture();
    let body = delivered_body(&fixture);
    // Edited without the managed header: still a proposal, never overwritten.
    std::fs::write(&body, "Show the evidence and the diff.\n").unwrap();
    let card = body_card(&fixture, &body);
    assert!(
        card.diff.contains("+Show the evidence and the diff."),
        "{card:?}"
    );
    assert_eq!(
        std::fs::read_to_string(&body).unwrap(),
        "Show the evidence and the diff.\n"
    );
    let again = fixture.sync_with("");
    assert_eq!(again.proposals.len(), 1, "{again:?}");
    // The card has its own label, and one text for every tool means no
    // "only this tool" answer.
    assert_eq!(
        card.reason_code,
        Some(wenlan_types::rulesync::RulesSetupCode::ReadWhenNeededEdit)
    );
    let queue = super::super::review_list::local_queue(&fixture.setup).unwrap();
    let item = queue.items.iter().find(|item| item.id == card.id).unwrap();
    assert_eq!(
        item.answers,
        vec![
            wenlan_types::rulesync::PullbackAction::AllTools,
            wenlan_types::rulesync::PullbackAction::Revert
        ]
    );

    let accepted = review_file(&fixture, &card, PullbackAction::AllTools, None).unwrap();
    assert!(accepted.blocked.is_empty(), "{accepted:?}");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        manifest.master.read_when_needed["pr-proof"].body,
        "Show the evidence and the diff.\n"
    );
    assert_eq!(
        std::fs::read_to_string(&body).unwrap(),
        "<!-- managed by Wenlan: edit on the Rules page -->\n\nShow the evidence and the diff.\n"
    );
    let settled = fixture.sync_with("");
    assert!(
        settled.written.is_empty() && settled.proposals.is_empty() && settled.blocked.is_empty(),
        "{settled:?}"
    );
}

#[test]
fn declining_an_edited_body_file_puts_wenlans_text_back() {
    use super::super::tests::review_file;
    use wenlan_types::rulesync::PullbackAction;

    let fixture = adopted_fixture();
    let body = delivered_body(&fixture);
    let delivered = std::fs::read_to_string(&body).unwrap();
    std::fs::write(&body, format!("{delivered}Sneaky extra line.\n")).unwrap();
    let card = body_card(&fixture, &body);
    assert!(std::fs::read_to_string(&body).unwrap().contains("Sneaky"));

    let declined = review_file(&fixture, &card, PullbackAction::Revert, None).unwrap();
    assert!(declined.blocked.is_empty(), "{declined:?}");
    assert_eq!(std::fs::read_to_string(&body).unwrap(), delivered);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        manifest.master.read_when_needed["pr-proof"].body,
        "Show the evidence.\n"
    );
    let settled = fixture.sync_with("");
    assert!(
        settled.proposals.is_empty() && settled.blocked.is_empty(),
        "{settled:?}"
    );
}

#[test]
fn an_edited_body_file_is_refused_new_text_but_other_items_still_deliver() {
    use super::super::tests::{CLAUDE, CODEX};

    let fixture = adopted_fixture();
    let body = delivered_body(&fixture);
    std::fs::write(&body, "Hand edit.\n").unwrap();
    // Wenlan's text for the item changes while the edit is unsettled, and a
    // second item arrives.
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    manifest
        .master
        .read_when_needed
        .get_mut("pr-proof")
        .unwrap()
        .body = "Wenlan's newer text.\n".into();
    manifest.master.read_when_needed.insert(
        "release-notes".into(),
        wenlan_core::rulesync_personal::ReadWhenNeeded::parse_document(
            "When: Before a release\n\nWrite the notes.\n",
        )
        .unwrap(),
    );
    {
        let _lock = fixture.setup.lock().unwrap();
        fixture.setup.save(&manifest).unwrap();
    }
    let report = fixture.sync_with("");
    assert!(
        report
            .blocked
            .iter()
            .any(|line| line.contains("pr-proof.md") && line.contains("newer text")),
        "{report:?}"
    );
    assert_eq!(std::fs::read_to_string(&body).unwrap(), "Hand edit.\n");
    assert!(body_file(&fixture, "release-notes").exists());
    let pointer = pointer_line(&fixture, "release-notes", "Before a release");
    for path in [CLAUDE, CODEX] {
        assert!(fixture.text(path).contains(&pointer), "{path}");
    }
}

#[test]
fn a_body_file_deleted_by_hand_stays_absent_with_a_notice_like_a_rule_file() {
    let fixture = adopted_fixture();
    let body = delivered_body(&fixture);
    std::fs::remove_file(&body).unwrap();
    for _ in 0..2 {
        let report = fixture.sync_with("");
        assert!(
            report
                .blocked
                .iter()
                .any(|line| line.contains("pr-proof.md") && line.contains("removed outside Wenlan")),
            "{report:?}"
        );
        assert!(!body.exists());
    }
}

/// An item in the master that no plan delivered, next to one that works.
fn add_items_directly(fixture: &Fixture, shared_line: &str) {
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    manifest
        .master
        .set_read_when_needed("pr-proof", PR_PROOF)
        .unwrap();
    manifest
        .master
        .set_read_when_needed("fine", "When: Before a release\n\nCheck the notes.\n")
        .unwrap();
    manifest.master.shared.push_str(shared_line);
    fixture.setup.save(&manifest).unwrap();
}

fn assert_only_that_item_is_held(fixture: &Fixture, report: &RulesSyncReport, shared_line: &str) {
    use super::super::tests::{CLAUDE, CODEX};
    let held = pointer_line(fixture, "pr-proof", "Before opening a pull request");
    let fine = pointer_line(fixture, "fine", "Before a release");
    assert!(
        report
            .blocked
            .iter()
            .any(|reason| reason.contains("pr-proof.md")),
        "{report:?}"
    );
    for path in [CLAUDE, CODEX] {
        let text = fixture.text(path);
        assert!(text.contains(shared_line), "{text}");
        assert!(text.contains(&fine), "{text}");
        assert!(!text.contains(&held), "{text}");
    }
    assert!(body_file(fixture, "fine").exists());
}

#[test]
fn read_when_needed_foreign_file_holds_only_its_own_pointer() {
    let fixture = adopted_fixture();
    let body = body_file(&fixture, "pr-proof");
    std::fs::create_dir_all(body.parent().unwrap()).unwrap();
    std::fs::write(&body, "Not Wenlan's.\n").unwrap();
    add_items_directly(&fixture, "A new shared rule.\n");
    let report = fixture.sync_generated(&[]);
    assert_only_that_item_is_held(&fixture, &report, "A new shared rule.");
    assert_eq!(std::fs::read_to_string(&body).unwrap(), "Not Wenlan's.\n");

    // The next sync retries once the path is free.
    std::fs::remove_file(&body).unwrap();
    fixture.sync_generated(&[]);
    assert!(body.exists());
    assert!(fixture
        .text(super::super::tests::CLAUDE)
        .contains(&pointer_line(
            &fixture,
            "pr-proof",
            "Before opening a pull request"
        )));
}

#[cfg(unix)]
#[test]
fn read_when_needed_symlink_at_a_body_path_holds_only_its_own_pointer() {
    let fixture = adopted_fixture();
    let body = body_file(&fixture, "pr-proof");
    let target = fixture.setup.home.join("elsewhere.md");
    std::fs::write(&target, "Somebody's file.\n").unwrap();
    std::fs::create_dir_all(body.parent().unwrap()).unwrap();
    std::os::unix::fs::symlink(&target, &body).unwrap();
    add_items_directly(&fixture, "A new shared rule.\n");
    let report = fixture.sync_generated(&[]);
    assert_only_that_item_is_held(&fixture, &report, "A new shared rule.");
    assert_eq!(
        std::fs::read_to_string(&target).unwrap(),
        "Somebody's file.\n"
    );
    assert!(std::fs::symlink_metadata(&body)
        .unwrap()
        .file_type()
        .is_symlink());
}

#[test]
fn read_when_needed_failed_body_write_leaves_no_pointer_to_it() {
    use super::super::tests::{fixture_rule_renderer, fixture_skill_renderer, CLAUDE, CODEX};

    let fixture = adopted_fixture();
    add_items_directly(&fixture, "A new shared rule.\n");
    let root = fixture.setup.home_files().unwrap();
    let _lock = fixture.setup.lock().unwrap();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    // An unfinished journal entry over the rules folder makes every body
    // write there come back as changed since it was planned.
    manifest.pending.push(Pending {
        path: PathBuf::from(".wenlan/rules"),
        seen: Snapshot::Absent,
        desired: Snapshot::Absent,
        kind: None,
        allow_link: false,
    });
    let report = fixture
        .setup
        .sync_locked(
            &root,
            &mut manifest,
            &crate::skill_grow::tfl(&[]),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    drop(_lock);
    assert!(!body_file(&fixture, "pr-proof").exists(), "{report:?}");
    for path in [CLAUDE, CODEX] {
        let text = fixture.text(path);
        assert!(text.contains("A new shared rule."), "{text}");
        assert!(!text.contains("Read when needed"), "{text}");
    }
}

fn delivered_pointer_fixture() -> (Fixture, String) {
    let fixture = adopted_fixture();
    apply(
        &fixture,
        &propose(&fixture, vec![read_when_needed_edit("pr-proof", PR_PROOF)]),
    )
    .unwrap();
    let pointer = pointer_line(&fixture, "pr-proof", "Before opening a pull request");
    (fixture, pointer)
}

#[test]
fn editing_a_generated_pointer_line_is_refused_with_a_repair_instruction() {
    use super::super::tests::CODEX;

    let (fixture, pointer) = delivered_pointer_fixture();
    let delivered = fixture.text(CODEX);
    let edited = delivered.replace(&pointer, "- Before anything, read nothing");
    assert_ne!(edited, delivered);
    fixture.write(CODEX, &edited);
    let report = fixture.sync_with("");
    assert!(
        report
            .blocked
            .iter()
            .any(|reason| reason.contains("Rules page") && reason.contains("read-when-needed")),
        "{report:?}"
    );
    assert!(report.proposals.is_empty(), "{report:?}");
    // The edit stays in the file; nothing was kept as an override.
    assert_eq!(fixture.text(CODEX), edited);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overrides.is_empty());
    assert!(!manifest.master.overlays["codexcli"].contains("read nothing"));
}

#[test]
fn editing_an_authored_line_right_above_the_pointer_section_still_works() {
    use super::super::tests::CODEX;

    let (fixture, pointer) = delivered_pointer_fixture();
    let delivered = fixture.text(CODEX);
    let edited = delivered.replace("Codex only.\n", "Codex only, twice.\n");
    assert_ne!(edited, delivered);
    fixture.write(CODEX, &edited);
    let report = fixture.sync_with("");
    assert!(
        !report
            .blocked
            .iter()
            .any(|reason| reason.contains("Rules page")),
        "{report:?}"
    );
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overlays["codexcli"].contains("Codex only, twice."));
    let text = fixture.text(CODEX);
    assert_eq!(text.matches(&pointer).count(), 1, "{text}");
}

/// Every file under `dir`, read as text, so a test can say what no file holds.
fn every_text_file(dir: &std::path::Path) -> Vec<(PathBuf, String)> {
    let mut found = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else {
        return found;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(every_text_file(&path));
        } else if let Ok(text) = std::fs::read_to_string(&path) {
            found.push((path, text));
        }
    }
    found
}

/// UX-SKILL-31: a new user ends with no "How I work" text in any file.
#[test]
fn how_i_work_a_new_user_with_nothing_to_merge_gets_no_heading_anywhere() {
    use super::super::tests::CODEX;
    let heading = wenlan_core::skill_grow::HOW_I_WORK_HEADING;
    for one_tool in [false, true] {
        let fixture = Fixture::plain();
        if one_tool {
            std::fs::create_dir(fixture.setup.home.join(".codex")).unwrap();
            fixture.write(CODEX, "An existing local rule.\n");
        }
        fixture.setup.mark_empty_page_rules().unwrap();
        if one_tool {
            fixture.adopt_from_plan();
            // No page rule exists, and generated lines would come from page
            // rules only, so the sync delivers none.
            assert!(fixture.sync_generated(&[]).blocked.is_empty());
        }
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert_eq!(manifest.page_rules, PageRulesState::Merged);
        assert!(!manifest.master.shared.contains(heading));
        for root in [&fixture.setup.home, &fixture.setup.data] {
            for (path, text) in every_text_file(root) {
                assert!(
                    !text.contains(heading),
                    "{} holds {heading}",
                    path.display()
                );
            }
        }
    }
}

/// UX-SKILL-31: no line leaves a tool file without the merge card.
#[test]
fn how_i_work_block_stays_until_the_person_merges_then_each_line_is_there_once() {
    use super::super::tests::CODEX;
    let fixture = adopted_fixture();
    let generated = ["Read the decision log.".to_owned()];
    fixture.sync_generated(&generated);
    let before = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
    // Not answered yet: the tool file keeps the old block and its line.
    assert_eq!(
        fixture.setup.load().unwrap().unwrap().page_rules,
        PageRulesState::Unanswered
    );
    assert!(before.contains("## My rules\n"), "{before}");
    assert!(!before.contains("How I work"), "{before}");
    assert_eq!(before.matches(&generated[0]).count(), 1);
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule(&generated[0], "page", 2)],
        ..Default::default()
    };
    let plan = preview_page_move(&fixture, snapshot.clone(), &generated);
    // The card names what moves before anything is written.
    assert_eq!(plan.page_merge.as_ref().unwrap().rule_count, 1);
    assert_eq!(
        std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap(),
        before
    );
    fixture
        .setup
        .apply_plan(
            &plan.id,
            None,
            &crate::skill_grow::tfl(&generated),
            Some(snapshot),
            &fixture_rule_renderer,
        )
        .unwrap();
    assert!(fixture.sync_generated(&generated).blocked.is_empty());
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.page_rules, PageRulesState::Merged);
    assert_eq!(manifest.master.shared.matches(&generated[0]).count(), 1);
    let after = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
    assert_eq!(after.matches(&generated[0]).count(), 1, "{after}");
    assert!(!after.contains("How I work"), "{after}");
    assert!(!manifest.master.shared.contains("How I work"));
}

/// Turns the page-rule block of every delivered tool file back into the one
/// an older version wrote, under "How I work", as a 0.22.9 home has it.
fn as_older_how_i_work_delivery(fixture: &Fixture, first_line: &str) {
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let new = format!("## My rules\n\n- {first_line}");
    let old = format!("## How I work\n\n- {first_line}");
    let mut changed = 0;
    for (path, delivery) in manifest.delivered.iter_mut() {
        let Kind::Rule { base, .. } = &mut delivery.kind else {
            continue;
        };
        if !base.contains(&new) {
            continue;
        }
        *base = base.replace(&new, &old);
        let older = |snapshot: &mut Snapshot| {
            if let Snapshot::File { bytes, .. } = snapshot {
                *bytes = String::from_utf8(bytes.clone())
                    .unwrap()
                    .replace(&new, &old)
                    .into_bytes();
            }
        };
        older(&mut delivery.delivered);
        if let Some(observed) = delivery.observed.as_mut() {
            older(observed);
        }
        let file = fixture.setup.home.join(path);
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text.replace(&new, &old)).unwrap();
        changed += 1;
    }
    assert!(changed > 0, "no tool file held the page rules");
    fixture.setup.save(&manifest).unwrap();
}

/// UX-SKILL-31: a home that never answered the move card or declined it,
/// including one an older version gave a "How I work" block, ends its next
/// sync with no "How I work" text in any tool file and every page rule still
/// there once, now under "My rules".
#[test]
fn how_i_work_an_unanswered_or_declined_home_syncs_to_my_rules_with_every_line() {
    let snapshot = PageRuleSnapshot {
        rules: vec![
            page_rule("Read the decision log.", "page", 2),
            page_rule("Name the risk first.", "page", 3),
        ],
        ..Default::default()
    };
    let generated: Vec<String> = snapshot
        .rules
        .iter()
        .map(|rule| rule.text.clone())
        .collect();
    for (declines, older_block) in [(0, false), (0, true), (1, true), (2, true)] {
        let fixture = adopted_fixture();
        assert!(fixture.sync_generated(&generated).blocked.is_empty());
        if older_block {
            as_older_how_i_work_delivery(&fixture, &generated[0]);
        }
        for _ in 0..declines {
            let plan = preview_page_move(&fixture, snapshot.clone(), &generated);
            fixture
                .setup
                .decline_page_plan(&plan.id, &snapshot)
                .unwrap();
        }
        let report = fixture.sync_generated(&generated);
        assert!(report.blocked.is_empty(), "{report:?}");
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert_ne!(manifest.page_rules, PageRulesState::Merged);
        assert_eq!(manifest.how_i_work_heading_kept, declines == 2);
        let mut tool_files = 0;
        for (path, delivery) in &manifest.delivered {
            if !matches!(delivery.kind, Kind::Rule { .. }) {
                continue;
            }
            let text = std::fs::read_to_string(fixture.setup.home.join(path)).unwrap();
            let case = format!(
                "declines {declines}, older {older_block}, {}",
                path.display()
            );
            assert!(!text.contains("How I work"), "{case}: {text}");
            assert!(text.contains("## My rules\n"), "{case}: {text}");
            for line in &generated {
                assert_eq!(text.matches(line.as_str()).count(), 1, "{case}: {text}");
            }
            tool_files += 1;
        }
        assert!(tool_files > 0);
        for (path, text) in every_text_file(&fixture.setup.home) {
            assert!(!text.contains("How I work"), "{} holds it", path.display());
        }
    }
}

/// A person whose shared rules got the older heading from the 0.22.9 move,
/// which recorded each moved line's page; `from_pages: false` is a person who
/// wrote a "How I work" heading of their own.
fn shared_with_how_i_work_heading(from_pages: bool) -> (Fixture, String) {
    let fixture = adopted_fixture();
    let line = "- Read the decision log.\n".to_owned();
    {
        let _lock = fixture.setup.lock().unwrap();
        let mut manifest = fixture.setup.load().unwrap().unwrap();
        manifest.page_rules = PageRulesState::Merged;
        let shared = format!("{}\n## How I work\n\n{line}", manifest.master.shared);
        let layer = PersonalRuleLayer::Shared;
        let mut lines = vec![None; shared.split_inclusive('\n').count()];
        if from_pages {
            let rule = page_rule(line.trim_start_matches("- ").trim(), "page", 2);
            let mut origin = pages::page_origin(None, false);
            origin
                .pages
                .push(wenlan_types::personal_rules::PersonalRulePageOrigin {
                    location: rule.location,
                    rule_id: rule.rule_id,
                    author: None,
                    proposer: PAGES_PROPOSER.into(),
                    confirmer: "person".into(),
                });
            *lines.last_mut().unwrap() = Some(origin);
        }
        manifest
            .personal_rule_origins
            .retain(|record| record.layer != layer);
        manifest.personal_rule_origins.push(
            wenlan_types::personal_rules::PersonalRuleLayerOrigins {
                content_digest: personal_rule_content_digest(&layer, &shared).unwrap(),
                layer,
                lines,
            },
        );
        manifest.master.shared = shared;
        fixture.setup.save(&manifest).unwrap();
    }
    assert!(fixture.sync_generated(&[]).blocked.is_empty());
    (fixture, line)
}

fn merged_with_old_heading() -> (Fixture, String) {
    shared_with_how_i_work_heading(true)
}

/// UX-SKILL-31: a "How I work" heading the person wrote is theirs: no card
/// offers to take it out, and nothing claims Wenlan added it.
#[test]
fn how_i_work_heading_the_person_wrote_gets_no_card() {
    let (fixture, _) = shared_with_how_i_work_heading(false);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.shared.contains("## How I work\n"));
    assert!(!pages::heading_drop_offered(&manifest));
}

fn heading_drop_plan(fixture: &Fixture) -> PersonalRulePlan {
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(pages::heading_drop_offered(&manifest));
    let pages = PagePlan::heading_drop();
    let prepared = fixture
        .setup
        .prepare_page_plan(
            &manifest,
            &pages,
            &crate::skill_grow::tfl(&[]),
            Some(PAGES_PROPOSER.into()),
            &fixture_rule_renderer,
        )
        .unwrap();
    remember_plan(
        &fixture.setup,
        prepared,
        Vec::new(),
        None,
        Some(pages),
        false,
    )
    .unwrap()
}

/// UX-SKILL-31: the old heading leaves only through a card; every line stays.
#[test]
fn how_i_work_old_heading_in_shared_rules_goes_only_after_its_card() {
    use super::super::tests::CODEX;
    let (fixture, line) = merged_with_old_heading();
    let before = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
    assert!(before.contains("## How I work\n"), "{before}");
    let plan = heading_drop_plan(&fixture);
    assert!(plan.removes_heading);
    assert!(plan.page_merge.is_none());
    let diff = &plan.changes[0].diff;
    assert!(diff.contains("-## How I work"), "{diff}");
    // Showing the card writes nothing.
    assert_eq!(
        std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap(),
        before
    );
    fixture
        .setup
        .apply_plan(
            &plan.id,
            None,
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(!manifest.master.shared.contains("How I work"));
    assert_eq!(manifest.master.shared.matches(line.as_str()).count(), 1);
    assert!(!pages::heading_drop_offered(&manifest));
    let after = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
    assert!(!after.contains("How I work"), "{after}");
    assert_eq!(after.matches(line.as_str()).count(), 1, "{after}");
    // Every other line of the tool file is still there, word for word.
    for kept in before.lines().filter(|text| !text.contains("How I work")) {
        assert!(after.contains(kept), "{kept:?} went missing: {after}");
    }
}

/// UX-SKILL-31: "Keep it" changes no file and the card is not offered again.
#[test]
fn how_i_work_keeping_the_old_heading_changes_nothing_and_is_not_asked_again() {
    use super::super::tests::CODEX;
    let (fixture, _) = merged_with_old_heading();
    let before = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
    let shared = fixture.setup.load().unwrap().unwrap().master.shared;
    let plan = heading_drop_plan(&fixture);
    fixture.setup.keep_how_i_work_heading(&plan.id).unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.how_i_work_heading_kept);
    assert!(!pages::heading_drop_offered(&manifest));
    assert_eq!(manifest.master.shared, shared);
    assert!(fixture.sync_generated(&[]).blocked.is_empty());
    assert_eq!(
        std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap(),
        before
    );
}

/// UX-SKILL-31: a person who declined the 0.22.9 move is asked once more;
/// a yes moves the lines with no heading, a second no keeps the block.
#[test]
fn how_i_work_a_person_who_declined_is_asked_once_more_and_keeps_every_line() {
    use super::super::tests::CODEX;
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule("Read the decision log.", "page", 2)],
        ..Default::default()
    };
    let generated = [snapshot.rules[0].text.clone()];
    for accept in [false, true] {
        let fixture = adopted_fixture();
        fixture.sync_generated(&generated);
        let plan = preview_page_move(&fixture, snapshot.clone(), &generated);
        fixture
            .setup
            .decline_page_plan(&plan.id, &snapshot)
            .unwrap();
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert_eq!(manifest.page_rules, PageRulesState::Declined);
        assert!(pages::merge_offered(&manifest));
        let block = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
        assert_eq!(block.matches(&generated[0]).count(), 1, "{block}");
        let plan = preview_page_move(&fixture, snapshot.clone(), &generated);
        if accept {
            fixture
                .setup
                .apply_plan(
                    &plan.id,
                    None,
                    &crate::skill_grow::tfl(&generated),
                    Some(snapshot.clone()),
                    &fixture_rule_renderer,
                )
                .unwrap();
            assert!(fixture.sync_generated(&generated).blocked.is_empty());
            let after = std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap();
            assert!(!after.contains("How I work"), "{after}");
            assert_eq!(after.matches(&generated[0]).count(), 1, "{after}");
        } else {
            fixture
                .setup
                .decline_page_plan(&plan.id, &snapshot)
                .unwrap();
            let manifest = fixture.setup.load().unwrap().unwrap();
            assert!(manifest.how_i_work_heading_kept);
            assert!(!pages::merge_offered(&manifest));
            assert!(fixture.sync_generated(&generated).blocked.is_empty());
            assert_eq!(
                std::fs::read_to_string(fixture.setup.home.join(CODEX)).unwrap(),
                block
            );
        }
    }
}

/// UX-SKILL-31: a new rule goes in the opening section, never under a
/// heading it has nothing to do with.
#[test]
fn how_i_work_a_new_shared_line_goes_before_the_first_heading() {
    let shared = "Opening rule.\n\n## Writing\n\n- Short sentences.\n";
    assert_eq!(
        pages::with_shared_line(shared, "Check the receipt."),
        "Opening rule.\n- Check the receipt.\n\n## Writing\n\n- Short sentences.\n"
    );
    assert_eq!(
        pages::with_shared_line("## Writing\n\n- Short.\n", "Check the receipt."),
        "- Check the receipt.\n\n## Writing\n\n- Short.\n"
    );
    assert_eq!(
        pages::with_shared_line("", "Check the receipt."),
        "- Check the receipt.\n"
    );
}

/// A Claude file that loads the shared rules through an `@` line holds none
/// of them itself, the shape a setup script writes.
const IMPORT_FILE: &str = "@~/.agents/AGENTS.md\nClaude only.\n";

fn claude_bytes(fixture: &Fixture) -> Vec<u8> {
    std::fs::read(fixture.setup.home.join(super::super::tests::CLAUDE)).unwrap()
}

/// The person saved `text` as Claude's rule file and answered its card with
/// Keep Claude Code's own version.
fn keep_claude_version(fixture: &Fixture, text: &str) -> Vec<u8> {
    use super::super::tests::{pullback_file, review_file, CLAUDE};
    use wenlan_types::rulesync::PullbackAction;
    fixture.write(CLAUDE, text);
    let card = pullback_file(&fixture.sync_with(""), CLAUDE);
    let answered = review_file(fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    assert!(answered.blocked.is_empty(), "{answered:?}");
    assert_eq!(claude_bytes(fixture), text.as_bytes());
    claude_bytes(fixture)
}

fn claude_row(fixture: &Fixture) -> wenlan_types::rulesync::RulesToolStatus {
    let status = fixture.setup.status().unwrap();
    status
        .tools
        .iter()
        .find(|row| row.tool.id == "claude-code")
        .cloned()
        .unwrap_or_else(|| panic!("{status:?}"))
}

/// Every writer that can touch a rule file, run in turn. Returns Claude's
/// bytes before and after each, named by writer.
fn run_every_writer(fixture: &Fixture) -> Vec<(&'static str, Vec<u8>, Vec<u8>)> {
    let mut seen = Vec::new();
    let mut step = |name: &'static str, run: &dyn Fn()| {
        let before = claude_bytes(fixture);
        run();
        seen.push((name, before, claude_bytes(fixture)));
    };
    step("rule change from the person", &|| {
        let master = fixture.setup.load().unwrap().unwrap().master;
        let plan = propose_with_origin(
            fixture,
            vec![PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text: format!("{}Reply in English by default.\n", master.shared),
                remove: false,
            }],
            None,
            None,
        );
        assert!(plan.blocked_tools.is_empty(), "{plan:?}");
        apply(fixture, &plan).unwrap();
    });
    step("rule change from an AI tool", &|| {
        let plan = add_shared_line(fixture, "Run the tests first.");
        assert!(plan.blocked_tools.is_empty(), "{plan:?}");
        apply(fixture, &plan).unwrap();
        // Shared changes still reach the other tools.
        let codex = fixture.text(super::super::tests::CODEX);
        for line in ["Reply in English by default.", "Run the tests first."] {
            assert!(codex.contains(line), "{codex}");
        }
    });
    step("sync with a changed render", &|| {
        let report = fixture.sync_with("<!-- pinned -->\n");
        assert!(report.blocked.is_empty(), "{report:?}");
    });
    step("hand edit of the shared file, then sync", &|| {
        fixture.write(
            SHARED_RULES,
            &format!("{}Edited by hand.\n", fixture.text(SHARED_RULES)),
        );
        fixture.sync_with("<!-- pinned again -->\n");
    });
    step("share", &|| share_fixture_rules(fixture));
    step("restore", &|| {
        fixture.setup.restore().unwrap();
    });
    seen
}

#[test]
fn ux_skill_37_a_tool_that_keeps_its_own_version_is_never_written() {
    use super::super::tests::CLAUDE;
    use wenlan_types::rulesync::{RulesSetupCode, RulesToolState};
    let fixture = adopted_fixture();
    let bytes = keep_claude_version(&fixture, IMPORT_FILE);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert!(manifest.master.overrides.is_empty());
    assert!(!manifest.delivered.contains_key(Path::new(CLAUDE)));
    assert!(manifest.current_scope_reviews().next().is_none());

    // Its row says so; it needs no attention and asks for no sync.
    let status = fixture.setup.status().unwrap();
    assert!(status.in_sync, "{status:?}");
    let row = claude_row(&fixture);
    assert_eq!(
        (row.state, row.reason_code),
        (
            RulesToolState::UpToDate,
            Some(RulesSetupCode::RuleFileOwnVersion)
        ),
        "{row:?}"
    );

    // A hand edit of its file makes no card and no write.
    let edited = format!("{IMPORT_FILE}A hand-added line.\n");
    fixture.write(CLAUDE, &edited);
    let report = fixture.sync_with("");
    assert!(report.proposals.is_empty(), "{report:?}");
    assert!(report.blocked.is_empty(), "{report:?}");
    assert_eq!(claude_bytes(&fixture), edited.as_bytes());
    fixture.write(CLAUDE, IMPORT_FILE);

    let seen = run_every_writer(&fixture);
    for (writer, before, after) in &seen {
        assert_eq!(before, &bytes, "{writer}");
        assert_eq!(after, &bytes, "{writer} wrote Claude's file");
    }
}

/// The negative control: the same writers on a Claude file whose edit keeps
/// every shared line. That edit stays managed, and each writer that changes
/// what Wenlan delivers rewrites the file.
#[test]
fn ux_skill_37_an_edit_that_keeps_every_shared_line_stays_managed() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    let delivered = fixture.text(CLAUDE);
    keep_claude_version(&fixture, &format!("{delivered}A Claude-only rule.\n"));
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.kept_own_rule_files.is_empty());
    assert!(manifest.delivered.contains_key(Path::new(CLAUDE)));
    assert!(manifest.master.overlays[CLAUDE_RULES].contains("A Claude-only rule."));
    assert_eq!(claude_row(&fixture).reason_code, None);

    let seen = run_every_writer(&fixture);
    for (writer, before, after) in &seen {
        if *writer == "share" {
            continue;
        }
        assert_ne!(before, after, "{writer} left a managed file as it was");
    }
}

#[test]
fn ux_skill_37_a_kept_version_saved_by_0_22_10_is_released_on_load() {
    use super::super::tests::{CLAUDE, CODEX};
    let fixture = adopted_fixture();
    fixture.write(CLAUDE, IMPORT_FILE);
    let bytes = claude_bytes(&fixture);
    let has_claude_card = |report: &RulesSyncReport| {
        report.proposals.iter().any(|card| {
            card.files
                .iter()
                .any(|file| Path::new(file) == Path::new(CLAUDE))
        })
    };
    // Its edit is waiting as a card.
    assert!(has_claude_card(&fixture.sync_with("")));
    // "Keep in Claude Code only" in 0.22.10 stored the file as an override
    // that blocked every later shared change.
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let base = manifest.master.authored_rule_text(CLAUDE_RULES);
    manifest.master.overrides.insert(
        CLAUDE_RULES.into(),
        LocalText {
            base,
            edited: IMPORT_FILE.into(),
        },
    );
    // Answering the card cleared it and recorded the file as seen.
    manifest.scope_reviews.clear();
    manifest.scope_review_heads.clear();
    let delivery = manifest.delivered.get_mut(Path::new(CLAUDE)).unwrap();
    let mut seen = delivery.delivered.clone();
    if let Snapshot::File { bytes: seen, .. } = &mut seen {
        *seen = bytes.clone();
    }
    delivery.observe(seen);
    fixture.setup.save(&manifest).unwrap();
    let loaded = fixture.setup.load().unwrap().unwrap();
    assert!(loaded.master.overrides.is_empty());
    assert!(loaded.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert!(!loaded.delivered.contains_key(Path::new(CLAUDE)));
    // The card goes with the file.
    assert!(!has_claude_card(&fixture.sync_with("")));

    let plan = add_shared_line(&fixture, "Run the tests first.");
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    apply(&fixture, &plan).unwrap();
    assert!(fixture.text(CODEX).contains("Run the tests first."));
    assert_eq!(claude_bytes(&fixture), bytes);
}

/// The shape a real setup holds: Claude's file loads the shared rules with
/// an `@` line and adds its own section with headings, and the shared rules
/// changed after the 0.22.10 Keep was saved. The Keep still carries over.
#[test]
fn ux_skill_37_a_0_22_10_keep_of_an_import_file_with_its_own_section_carries_over() {
    use super::super::tests::{CLAUDE, CODEX};
    const OWN: &str = "@~/.agents/AGENTS.md\n\n# Claude notes\n\n- Prefer short replies.\n- Read the plan first.\n\n## Tools\n\n- Use the built-in search.\n";
    let fixture = adopted_fixture();
    fixture.write(CLAUDE, OWN);
    let bytes = claude_bytes(&fixture);
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let base = manifest.master.authored_rule_text(CLAUDE_RULES);
    manifest.master.overrides.insert(
        CLAUDE_RULES.into(),
        LocalText {
            base,
            edited: OWN.into(),
        },
    );
    // A shared line arrived after the Keep was saved.
    manifest.master.shared.push_str("Added after the keep.\n");
    manifest.scope_reviews.clear();
    manifest.scope_review_heads.clear();
    let delivery = manifest.delivered.get_mut(Path::new(CLAUDE)).unwrap();
    let mut seen = delivery.delivered.clone();
    if let Snapshot::File { bytes: seen, .. } = &mut seen {
        *seen = bytes.clone();
    }
    delivery.observe(seen);
    fixture.setup.save(&manifest).unwrap();

    let loaded = fixture.setup.load().unwrap().unwrap();
    assert!(
        loaded.master.overrides.is_empty(),
        "{:?}",
        loaded.master.overrides
    );
    assert!(loaded.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert_eq!(
        claude_row(&fixture).reason_code,
        Some(wenlan_types::rulesync::RulesSetupCode::RuleFileOwnVersion)
    );
    let plan = add_shared_line(&fixture, "Run the tests first.");
    apply(&fixture, &plan).unwrap();
    assert!(fixture.text(CODEX).contains("Run the tests first."));
    assert_eq!(claude_bytes(&fixture), bytes);
}

/// The shape found on a real 0.22.10 setup: Claude's file loads the shared
/// rules with an `@` line and adds its own section, 0.22.10 took that edit
/// in as Claude's own version, and its "Kept for this tool. Share across
/// tools?" card was still waiting. The upgrade keeps Claude's own version
/// and drops that card; it doesn't ask again or offer "Use in all tools".
#[test]
fn ux_skill_37_a_0_22_10_keep_with_its_card_still_waiting_carries_over() {
    use super::super::tests::{CLAUDE, CODEX};
    const OWN: &str = "@~/.agents/AGENTS.md\n\n# Claude notes\n\n- Prefer short replies.\n- Read the plan first.\n\n## Tools\n\n- Use the built-in search.\n";
    let fixture = adopted_fixture();
    fixture.write(CLAUDE, OWN);
    let bytes = claude_bytes(&fixture);
    let has_claude_card = |report: &RulesSyncReport| {
        report.proposals.iter().any(|card| {
            card.files
                .iter()
                .any(|file| Path::new(file) == Path::new(CLAUDE))
        })
    };
    // This build asks the person, and keeps asking after a reload.
    assert!(has_claude_card(&fixture.sync_with("")));
    assert!(has_claude_card(&fixture.sync_with("")));
    // 0.22.10 had taken the edit in as Claude's own version, recorded the
    // file as seen, and left its card waiting.
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let base = manifest.master.authored_rule_text(CLAUDE_RULES);
    manifest.master.overrides.insert(
        CLAUDE_RULES.into(),
        LocalText {
            base: base.clone(),
            edited: OWN.into(),
        },
    );
    let delivery = manifest.delivered.get_mut(Path::new(CLAUDE)).unwrap();
    let mut seen = delivery.delivered.clone();
    if let Snapshot::File { bytes: seen, .. } = &mut seen {
        *seen = bytes.clone();
    }
    delivery.observe(seen);
    let card = wenlan_types::rulesync::PullbackCard {
        id: "kept-0-22-10".into(),
        files: vec![CLAUDE.into()],
        diff: String::new(),
        reason: "Kept for this tool. Share across tools?".into(),
        kind: wenlan_types::rulesync::PullbackKind::Scope,
        reason_code: Some(wenlan_types::rulesync::RulesSetupCode::ScopeEdit),
        diff_codes: Vec::new(),
        leaves_shared: Vec::new(),
        empties_shared: Vec::new(),
        changes_own_lines: Vec::new(),
        only_in_its_tool: Vec::new(),
        removed: Vec::new(),
    };
    manifest
        .scope_review_heads
        .insert(CLAUDE.into(), card.id.clone());
    manifest.scope_reviews.insert(
        card.id.clone(),
        super::super::ScopeReview {
            path: CLAUDE.into(),
            before: base,
            after: OWN.into(),
            card,
            asks_to_keep: false,
        },
    );
    // A shared line arrived after.
    manifest.master.shared.push_str("Added after the keep.\n");
    fixture.setup.save(&manifest).unwrap();

    let loaded = fixture.setup.load().unwrap().unwrap();
    assert!(
        loaded.master.overrides.is_empty(),
        "{:?}",
        loaded.master.overrides
    );
    assert!(loaded.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert!(loaded.scope_reviews.is_empty());
    assert!(!has_claude_card(&fixture.sync_with("")));
    assert_eq!(
        claude_row(&fixture).reason_code,
        Some(wenlan_types::rulesync::RulesSetupCode::RuleFileOwnVersion)
    );
    let plan = add_shared_line(&fixture, "Run the tests first.");
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    apply(&fixture, &plan).unwrap();
    assert!(fixture.text(CODEX).contains("Run the tests first."));
    assert_eq!(claude_bytes(&fixture), bytes);
}

#[test]
fn ux_skill_37_a_kept_override_that_folds_stays_for_its_review() {
    let fixture = adopted_fixture();
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    let base = manifest.master.authored_rule_text(CLAUDE_RULES);
    manifest.master.overrides.insert(
        CLAUDE_RULES.into(),
        LocalText {
            edited: format!("{base}A Claude-only rule.\n"),
            base,
        },
    );
    fixture.setup.save(&manifest).unwrap();
    let loaded = fixture.setup.load().unwrap().unwrap();
    assert!(loaded.master.kept_own_rule_files.is_empty());
    assert!(loaded.master.overrides.contains_key(CLAUDE_RULES));
}

#[test]
fn ux_skill_37_using_the_shared_rules_again_writes_what_bring_in_previewed() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    let plan = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    assert_eq!(plan.files.len(), 1, "only Claude's rule file: {plan:?}");
    assert!(
        plan.skills.is_empty() && plan.settings.is_none(),
        "{plan:?}"
    );
    let change = plan
        .files
        .iter()
        .find(|file| file.path.ends_with("CLAUDE.md"))
        .unwrap_or_else(|| panic!("Claude's file is in the preview: {plan:?}"));
    let others = other_files(&fixture);
    // A full Bring in's token does not apply the one-tool plan.
    assert!(fixture
        .setup
        .adopt_using(&plan.token, fixture_rule_renderer, fixture_skill_renderer)
        .is_err());
    fixture
        .setup
        .adopt_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            &plan.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    assert_eq!(other_files(&fixture), others, "no other file changed");
    let written = fixture.text(CLAUDE);
    // The `@` line that loaded the shared rules is not kept next to them
    // (the same import handling as the first Bring in).
    assert!(!written.contains("@~/.agents/AGENTS.md"), "{written}");
    assert_eq!(written.matches("Claude only.").count(), 1, "{written}");
    let mut removed = Vec::new();
    let mut added = Vec::new();
    for line in change.diff.lines() {
        if line.starts_with("+++") || line.starts_with("---") {
            continue;
        }
        if let Some(line) = line.strip_prefix('-') {
            removed.push(line);
        } else if let Some(line) = line.strip_prefix('+') {
            added.push(line);
        }
    }
    let kept: Vec<&str> = IMPORT_FILE
        .lines()
        .filter(|line| !removed.contains(line))
        .collect();
    for line in written.lines() {
        assert!(
            added.contains(&line) || kept.contains(&line),
            "{line:?} written but not previewed: {}",
            change.diff
        );
    }
    for line in &added {
        assert!(written.lines().any(|written| written == *line), "{line:?}");
    }
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.kept_own_rule_files.is_empty());
    assert!(manifest.delivered.contains_key(Path::new(CLAUDE)));
    assert_eq!(claude_row(&fixture).reason_code, None);
    // Managed again: the next shared change reaches it.
    let next = add_shared_line(&fixture, "Run the tests first.");
    apply(&fixture, &next).unwrap();
    assert!(fixture.text(CLAUDE).contains("Run the tests first."));
}

/// Using the shared rules again in one tool writes that tool's file once,
/// exactly as previewed, generated part included, and no other file. The
/// approval is bound to those bytes: when the generated lines change after
/// the preview, nothing is written and the preview must be shown again. A
/// renderer that writes CRLF line ends shows the file is rendered as a sync
/// renders it, not the generated part added after the rendered file.
#[test]
fn ux_skill_37_using_the_shared_rules_again_previews_the_file_the_next_round_leaves() {
    use super::super::tests::{CLAUDE, CODEX};
    fn wrapped(target: &str, source: &str) -> Result<SkillFiles> {
        let path = personal_target(target).unwrap().rules.destination;
        let text = source.replace("\r\n", "\n").replace('\n', "\r\n");
        Ok(BTreeMap::from([(path.into(), text.into_bytes())]))
    }
    let sync = |fixture: &Fixture, lines: &[String]| {
        let generated = crate::skill_grow::ToolFileLines::from_lines(lines.to_vec());
        let root = fixture.setup.home_files().unwrap();
        let _lock = fixture.setup.lock().unwrap();
        let mut manifest = fixture.setup.load().unwrap().unwrap();
        fixture
            .setup
            .sync_locked(
                &root,
                &mut manifest,
                &generated,
                wrapped,
                fixture_skill_renderer,
            )
            .unwrap()
    };
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    sync(&fixture, &[]);
    let preview = |lines: &[String]| {
        fixture
            .setup
            .preview_adoption_of(
                Some((CLAUDE_RULES, &crate::skill_grow::tfl(lines))),
                wrapped,
                fixture_skill_renderer,
            )
            .unwrap()
    };
    let use_shared = |token: &str, lines: &[String]| {
        fixture.setup.adopt_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(lines))),
            token,
            wrapped,
            fixture_skill_renderer,
        )
    };
    let lines = vec!["Check the plan before editing.".to_owned()];
    let before = fixture.text(CLAUDE);
    let others = other_files(&fixture);
    let codex = fixture.text(CODEX);

    // The generated lines changed after the preview: refused, nothing written.
    let stale = preview(&[]);
    let refused = use_shared(&stale.token, &lines).unwrap_err();
    assert!(
        format!("{refused:#}").contains("Show the preview again"),
        "{refused:#}"
    );
    assert_eq!(fixture.text(CLAUDE), before);
    assert!(fixture
        .setup
        .load()
        .unwrap()
        .unwrap()
        .master
        .kept_own_rule_files
        .contains(CLAUDE_RULES));

    let plan = preview(&lines);
    let change = plan
        .files
        .iter()
        .find(|file| file.path.ends_with("CLAUDE.md"))
        .unwrap_or_else(|| panic!("Claude's file is in the preview: {plan:?}"));
    let report = use_shared(&plan.token, &lines).unwrap();
    assert!(report.blocked.is_empty(), "{report:?}");
    let written = fixture.text(CLAUDE);
    let (_, _, diff) =
        wenlan_core::rulesync_personal::describe_change(&change.path, &before, &written);
    assert_eq!(change.diff, diff, "the preview is the whole change");
    assert!(
        written.ends_with("- Check the plan before editing.\r\n")
            && written.matches('\n').count() == written.matches("\r\n").count(),
        "rendered as a sync renders it: {written:?}"
    );
    // Codex would take the new generated line in a sync, but this is
    // Claude's action: no other file is written.
    assert_eq!(other_files(&fixture), others, "no other file changed");
    assert_eq!(fixture.text(CODEX), codex);
    assert!(
        report
            .written
            .iter()
            .all(|path| path.ends_with("CLAUDE.md")),
        "{report:?}"
    );
    // The next round changes nothing more in Claude's file.
    sync(&fixture, &lines);
    assert_eq!(fixture.text(CLAUDE), written);
}

/// A setup brought in before 0.22.8 recorded no imported rule
/// files, so Claude's `@` line to the shared rules stayed next to the copy
/// written in, and Claude read them twice. A line that loads a file holding
/// the shared rules goes too.
#[test]
fn ux_skill_37_using_the_shared_rules_again_drops_the_import_an_older_setup_did_not_record() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    manifest.imported_rule_paths.clear();
    fixture.setup.save(&manifest).unwrap();
    assert!(fixture
        .setup
        .load()
        .unwrap()
        .unwrap()
        .imported_rule_paths
        .is_empty());
    let plan = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    fixture
        .setup
        .adopt_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            &plan.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    let written = fixture.text(CLAUDE);
    assert!(!written.contains("@~/.agents/AGENTS.md"), "{written}");
    assert_eq!(written.matches("Claude only.").count(), 1, "{written}");
}

/// A setup brought in before Wenlan recorded where each shared
/// rule came from was refused for every rule file once a rule was shared
/// after Bring in. Restore now puts the files back and says the shared rule
/// stays in the saved shared rules.
#[test]
fn ux_skill_37_restore_of_an_older_setup_puts_rule_files_back_after_a_later_shared_rule() {
    use super::super::tests::{CLAUDE, CODEX};
    let fixture = adopted_fixture();
    let backup = fixture.setup.load().unwrap().unwrap().backup;
    let plan = add_shared_line(&fixture, "Shared after Bring in.");
    apply(&fixture, &plan).unwrap();
    assert!(fixture.text(CODEX).contains("Shared after Bring in."));
    let path = fixture.setup.data.join(storage::MANIFEST);
    let mut legacy: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    legacy["state"]
        .as_object_mut()
        .unwrap()
        .remove("rule_origins_tracked");
    std::fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let restored = fixture.setup.restore().unwrap();
    assert!(restored.blocked.is_empty(), "{restored:?}");
    for file in [CLAUDE, CODEX] {
        let now = std::fs::read(fixture.setup.home.join(file)).unwrap();
        assert!(
            matches!(&backup[Path::new(file)], crate::rulesync_apply::Snapshot::File { bytes, .. } if *bytes == now),
            "{file} is back as before Wenlan"
        );
    }
    assert!(
        restored.message.contains("stay in your shared rules"),
        "{}",
        restored.message
    );
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.shared.contains("Shared after Bring in."));
}

/// Every file under the fake home except Claude's rule file, with its bytes.
fn other_files(fixture: &Fixture) -> BTreeMap<PathBuf, Vec<u8>> {
    use super::super::tests::CLAUDE;
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if let Ok(bytes) = std::fs::read(&path) {
                out.insert(path.strip_prefix(root).unwrap().to_path_buf(), bytes);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&fixture.setup.home, &fixture.setup.home, &mut out);
    out.remove(Path::new(CLAUDE));
    out
}

/// What Wenlan delivers to Claude's file in the fixture, before any keep.
const DELIVERED: &str = "# Shared\n\nOne rule.\nSecond rule.\nClaude only.\n";

/// Claude's own version as kept: a shared rule dropped.
const KEPT: &str = "# Shared\n\nOne rule.\nClaude only.\n";

/// The person kept Claude's own version, which drops a shared rule, and
/// later made the file `text`. Returns its bytes.
fn keep_and_edit(fixture: &Fixture, text: &str) -> Vec<u8> {
    use super::super::tests::CLAUDE;
    assert_eq!(fixture.text(CLAUDE), DELIVERED);
    keep_claude_version(fixture, KEPT);
    assert!(fixture
        .setup
        .load()
        .unwrap()
        .unwrap()
        .master
        .kept_own_rule_files
        .contains(CLAUDE_RULES));
    fixture.write(CLAUDE, text);
    claude_bytes(fixture)
}

/// Uses the shared rules again for Claude, through the one-tool action.
fn use_the_shared_rules_again(fixture: &Fixture) -> RulesSyncReport {
    let lines = crate::skill_grow::tfl(&[]);
    let plan = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &lines)),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    fixture
        .setup
        .adopt_of(
            Some((CLAUDE_RULES, &lines)),
            &plan.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap()
}

/// A kept file whose only difference from a shared line is spacing, with
/// the shared section's blank lines around it. Using the shared rules again
/// writes what a sync writes for a tool that never kept its own version:
/// the spacing edit does not come back as a line of its own, and no blank
/// lines pile up.
#[test]
fn ux_skill_37_using_the_shared_rules_again_writes_what_a_sync_writes() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    keep_and_edit(&fixture, "# Shared\n\nOne  rule.\n\n\nClaude only.\n");
    let used = use_the_shared_rules_again(&fixture);
    assert!(used.blocked.is_empty(), "{used:?}");
    assert_eq!(fixture.text(CLAUDE), DELIVERED);
}

/// A tool kept its file while it still held the part Wenlan writes under
/// "My rules", and the person typed a line under it. Using the shared rules
/// again writes that part once: the person's line stays, the copied heading
/// and rules are not taken as the tool's own. A line of theirs above the part
/// that reads like a page rule stays too, when a page rule changed since.
#[test]
fn ux_skill_37_using_the_shared_rules_again_writes_my_rules_once() {
    use super::super::tests::CLAUDE;
    let page_rules = ["Page rule.".to_string()];
    let lines = crate::skill_grow::tfl(&page_rules);
    let use_again = |fixture: &Fixture| {
        let before = fixture.text(CLAUDE);
        let plan = fixture
            .setup
            .preview_adoption_of(
                Some((CLAUDE_RULES, &lines)),
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let change = plan
            .files
            .iter()
            .find(|file| file.path == CLAUDE)
            .unwrap_or_else(|| panic!("{plan:?}"))
            .clone();
        let used = fixture
            .setup
            .adopt_of(
                Some((CLAUDE_RULES, &lines)),
                &plan.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(used.blocked.is_empty(), "{used:?}");
        let written = fixture.text(CLAUDE);
        let (_, _, diff) =
            wenlan_core::rulesync_personal::describe_change(&change.path, &before, &written);
        assert_eq!(change.diff, diff, "the preview is the whole change");
        // The next round changes nothing more.
        fixture.sync_generated(&page_rules);
        assert_eq!(fixture.text(CLAUDE), written);
        written
    };
    let count = |text: &str, line: &str| text.lines().filter(|l| *l == line).count();

    let fixture = adopted_fixture();
    keep_and_edit(
        &fixture,
        "# Shared\n\nOne rule.\nClaude only.\n\n\n## My rules\n\n- Page rule.\n- Claude mine.\n",
    );
    let written = use_again(&fixture);
    assert_eq!(count(&written, "## My rules"), 1, "{written}");
    assert_eq!(count(&written, "- Page rule."), 1, "{written}");
    assert_eq!(count(&written, "- Claude mine."), 1, "{written}");
    assert_eq!(count(&written, "Claude only."), 1, "{written}");
    assert!(!written.contains("\n\n\n"), "{written:?}");

    // A page rule changed since the file was kept.
    let fixture = adopted_fixture();
    keep_and_edit(
        &fixture,
        "# Shared\n\nOne rule.\n- Page rule.\n\n## My rules\n\n- Old page rule.\n- Page rule.\n",
    );
    let written = use_again(&fixture);
    assert_eq!(count(&written, "## My rules"), 1, "{written}");
    // The person's line and the page rule Wenlan writes.
    assert_eq!(count(&written, "- Page rule."), 2, "{written}");
    // Kept: Wenlan cannot tell an old page rule from a line of the person's.
    assert_eq!(count(&written, "- Old page rule."), 1, "{written}");

    // No "My rules" part in the kept file: a line that reads like a page rule
    // is the person's.
    let fixture = adopted_fixture();
    keep_and_edit(&fixture, "# Shared\n\nOne rule.\n- Page rule.\n");
    let written = use_again(&fixture);
    assert_eq!(count(&written, "- Page rule."), 2, "{written}");
}

/// The original was a link, and the person typed a line in the kept file.
/// Using the shared rules again takes the file as it stands as the
/// original, and a later restore gives it back, not the link.
#[cfg(unix)]
#[test]
fn ux_skill_37_using_the_shared_rules_again_after_a_linked_original_takes_the_file_as_it_stands() {
    use super::super::tests::CLAUDE;
    const LINKED: &str = "@~/.agents/AGENTS.md\n";
    let fixture = Fixture::new();
    let home = &fixture.setup.home;
    std::fs::create_dir_all(home.join("notes")).unwrap();
    std::fs::write(home.join("notes/claude.md"), LINKED).unwrap();
    std::fs::remove_file(home.join(CLAUDE)).unwrap();
    std::os::unix::fs::symlink(home.join("notes/claude.md"), home.join(CLAUDE)).unwrap();
    fixture.adopt_from_plan();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(matches!(
        manifest.backup[Path::new(CLAUDE)],
        Snapshot::Symlink { .. }
    ));
    let delivered = fixture.text(CLAUDE);
    assert!(delivered.contains("Second rule.\n"), "{delivered}");
    let own = delivered.replace("Second rule.\n", "");
    keep_claude_version(&fixture, &own);
    fixture.write(CLAUDE, &format!("Mine.\n{own}"));
    let kept = claude_bytes(&fixture);
    let used = use_the_shared_rules_again(&fixture);
    assert!(used.blocked.is_empty(), "{used:?}");
    assert_ne!(claude_bytes(&fixture), kept, "Wenlan wrote it");
    let report = fixture.setup.restore().unwrap();
    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(!home.join(CLAUDE).is_symlink());
    assert_eq!(claude_bytes(&fixture), kept);
    assert_eq!(
        std::fs::read_to_string(home.join("notes/claude.md")).unwrap(),
        LINKED
    );
}

/// Once a tool keeps its own version, its rule file is the person's. After
/// using the shared rules again, restore gives back the file exactly as it
/// was right before that, with every line the person typed.
#[test]
fn ux_skill_37_restore_after_using_the_shared_rules_again_gives_back_the_file_from_right_before() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    let before = keep_and_edit(&fixture, &format!("Mine first.\n{KEPT}Mine.\n"));
    let used = use_the_shared_rules_again(&fixture);
    assert!(used.blocked.is_empty(), "{used:?}");
    assert_ne!(claude_bytes(&fixture), before, "Wenlan wrote it");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(!manifest.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert!(
        matches!(
            manifest.backup.get(Path::new(CLAUDE)),
            Some(Snapshot::File { bytes, .. }) if *bytes == before
        ),
        "the backup is the file from right before"
    );
    let report = fixture.setup.restore().unwrap();
    assert!(report.blocked.is_empty(), "{report:?}");
    assert_eq!(claude_bytes(&fixture), before);
    assert!(
        !report.message.contains("keeps its own version"),
        "{}",
        report.message
    );
}

/// A kept tool can have no backup entry: a recovery drops the one Wenlan
/// made while the tool was using the shared rules again. Restore leaves
/// the file as it is, names it, and completes.
#[test]
fn ux_skill_37_restore_of_a_kept_tool_with_no_backup_leaves_its_file() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    let kept = keep_and_edit(&fixture, &format!("{KEPT}Mine.\n"));
    let mut manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.backup.remove(Path::new(CLAUDE)).is_some());
    fixture.setup.save(&manifest).unwrap();
    let report = fixture.setup.restore().unwrap();
    assert!(report.blocked.is_empty(), "{report:?}");
    assert!(
        report.message.contains(&format!(
            "{CLAUDE}: Claude Code keeps its own version, so restore left it as it is."
        )),
        "{}",
        report.message
    );
    assert_eq!(claude_bytes(&fixture), kept);
    assert!(!fixture.setup.load().unwrap().unwrap().adopted);
}

/// Runs the one-tool action for Claude in a child process that a crash
/// hook stops.
#[cfg(unix)]
#[test]
fn ux_skill_37_using_the_shared_rules_again_crash_helper() {
    let Some(root) = std::env::var_os("WENLAN_TEST_USE_AGAIN_ROOT").map(PathBuf::from) else {
        return;
    };
    let setup = Setup {
        home: root.join("home"),
        data: root.join("data"),
        binary: "unused".into(),
    };
    setup
        .adopt_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            &std::env::var("WENLAN_TEST_USE_AGAIN_TOKEN").unwrap(),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    panic!("the injected process exit was not reached");
}

/// A crash while a kept tool uses the shared rules again: right after the
/// write is journaled, staged, or swapped in with the old file set aside.
/// Every line the person typed is in the file after the recovery and after
/// the restore that follows.
#[cfg(unix)]
#[test]
fn ux_skill_37_a_crash_while_using_the_shared_rules_again_keeps_the_persons_lines() {
    use super::super::tests::CLAUDE;
    let typed = ["Mine first.", "Mine."];
    for point in [
        "journaled:CLAUDE.md",
        "staged:CLAUDE.md",
        "displaced:CLAUDE.md",
    ] {
        let fixture = adopted_fixture();
        let kept = keep_and_edit(&fixture, &format!("Mine first.\n{KEPT}Mine.\n"));
        let plan = fixture
            .setup
            .preview_adoption_of(
                Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "rulesync_routes::personal_rules::tests::ux_skill_37_using_the_shared_rules_again_crash_helper",
            ])
            .env("WENLAN_TEST_USE_AGAIN_ROOT", fixture.setup.home.parent().unwrap())
            .env("WENLAN_TEST_USE_AGAIN_TOKEN", &plan.token)
            .env("WENLAN_TEST_FILE_APPLY_CRASH", point)
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(76), "{point}: {child:?}");
        {
            let root = FileRoot::open_home(&fixture.setup.home).unwrap();
            let _lock = fixture.setup.lock().unwrap();
            let mut manifest = fixture.setup.load().unwrap().unwrap();
            fixture.setup.recover(&root, &mut manifest).unwrap();
            assert!(manifest.pending.is_empty(), "{point}");
            // After recovery: Claude still keeps its own version, and the
            // backup made for the use-again is gone with the addition.
            assert!(
                manifest.master.kept_own_rule_files.contains(CLAUDE_RULES),
                "{point}"
            );
            assert!(!manifest.backup.contains_key(Path::new(CLAUDE)), "{point}");
        }
        let text = fixture.text(CLAUDE);
        for line in typed {
            assert!(
                text.contains(line),
                "{point}: {line:?} after recovery: {text}"
            );
        }
        assert_eq!(claude_bytes(&fixture), kept, "{point}");
        // Restore leaves the kept file as it is and names it. After it, no
        // tool keeps its own version: Wenlan manages nothing.
        let report = fixture.setup.restore().unwrap();
        assert!(report.blocked.is_empty(), "{point}: {report:?}");
        assert!(
            report
                .message
                .contains("keeps its own version, so restore left it as it is"),
            "{point}: {}",
            report.message
        );
        let text = fixture.text(CLAUDE);
        for line in typed {
            assert!(
                text.contains(line),
                "{point}: {line:?} after restore: {text}"
            );
        }
        assert_eq!(claude_bytes(&fixture), kept, "{point}");
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(!manifest.adopted, "{point}");
        assert!(manifest.master.kept_own_rule_files.is_empty(), "{point}");
    }
}

#[test]
fn ux_skill_37_a_kept_tool_is_not_in_a_full_bring_in() {
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    let plan = fixture
        .setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    assert!(
        !plan
            .files
            .iter()
            .any(|file| file.path.ends_with("CLAUDE.md")),
        "{plan:?}"
    );
    let report = fixture.sync_with("");
    assert!(
        !report.message.contains("Additional tools available"),
        "{}",
        report.message
    );
}

#[test]
fn ux_skill_37_one_tool_action_needs_a_tool_that_keeps_its_own_version() {
    let fixture = adopted_fixture();
    let refused = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap_err();
    assert!(
        format!("{refused:#}").contains("doesn't keep its own version"),
        "{refused:#}"
    );
}

/// A kept file Wenlan can't write (here a link) is refused for the one-tool
/// action, preview and apply alike, and the setup stays as it was: the tool
/// still keeps its own version and can come back once the file is regular.
#[cfg(unix)]
#[test]
fn ux_skill_37_using_the_shared_rules_again_on_a_linked_file_is_refused_and_changes_nothing() {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    let home = &fixture.setup.home;
    std::fs::create_dir_all(home.join("notes")).unwrap();
    std::fs::write(home.join("notes/claude.md"), IMPORT_FILE).unwrap();
    std::fs::remove_file(home.join(CLAUDE)).unwrap();
    std::os::unix::fs::symlink(home.join("notes/claude.md"), home.join(CLAUDE)).unwrap();
    let before = fixture.setup.load().unwrap().unwrap();
    let preview = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap_err();
    assert!(
        format!("{preview:#}").contains("Nothing was changed"),
        "{preview:#}"
    );
    let applied = fixture
        .setup
        .adopt_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            "any",
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap_err();
    assert!(
        format!("{applied:#}").contains("Nothing was changed"),
        "{applied:#}"
    );
    let after = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        after.master.kept_own_rule_files,
        before.master.kept_own_rule_files
    );
    assert!(after.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert_eq!(after.master.overlays, before.master.overlays);
    assert!(after.delivered.keys().eq(before.delivered.keys()));
    assert!(!after.delivered.contains_key(Path::new(CLAUDE)));
    assert!(home.join(CLAUDE).is_symlink());
    // A regular file again: the way back works.
    std::fs::remove_file(home.join(CLAUDE)).unwrap();
    fixture.write(CLAUDE, IMPORT_FILE);
    let plan = fixture
        .setup
        .preview_adoption_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    fixture
        .setup
        .adopt_of(
            Some((CLAUDE_RULES, &crate::skill_grow::tfl(&[]))),
            &plan.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.kept_own_rule_files.is_empty());
    assert!(manifest.delivered.contains_key(Path::new(CLAUDE)));
}

#[tokio::test]
async fn ux_skill_37_an_ai_tool_cannot_use_the_shared_rules_again() {
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE};
    use wenlan_types::rulesync::{UseSharedAgainPreviewRequest, UseSharedAgainRequest};
    for (name, value) in [
        (wenlan_types::SESSION_HEADER, "claude-code:synthetic"),
        ("x-agent-name", "codex"),
    ] {
        let mut headers = HeaderMap::new();
        headers.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
        headers.insert(name, value.parse().unwrap());
        let state = std::sync::Arc::new(tokio::sync::RwLock::new(
            crate::state::ServerState::default(),
        ));
        let preview = super::super::use_shared_again_preview(
            State(state.clone()),
            headers.clone(),
            Json(UseSharedAgainPreviewRequest {
                home: "/nonexistent".into(),
                tool: "claude-code".into(),
            }),
        )
        .await;
        assert!(
            matches!(&preview, Err(crate::error::ServerError::ValidationError(m)) if m.contains("only the person")),
            "{name}"
        );
        let apply = super::super::use_shared_again(
            State(state),
            headers,
            Json(UseSharedAgainRequest {
                home: "/nonexistent".into(),
                tool: "claude-code".into(),
                token: "t".into(),
            }),
        )
        .await;
        assert!(
            matches!(&apply, Err(crate::error::ServerError::ValidationError(m)) if m.contains("only the person")),
            "{name}"
        );
    }
}

#[test]
fn ux_skill_37_a_history_restore_leaves_a_kept_tool_and_restores_the_rest() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    apply(&fixture, &propose(&fixture, edits)).unwrap();
    let changed = fixture.setup.load().unwrap().unwrap();
    let baseline =
        read_version(&fixture.setup, &changed, &changed.personal_rule_history[0]).unwrap();
    let kept = keep_claude_version(&fixture, IMPORT_FILE);
    let manifest = fixture.setup.load().unwrap().unwrap();
    let overlay = manifest.master.overlays.get(CLAUDE_RULES).cloned();
    let claude = PersonalRuleLayer::Tool {
        tool: CLAUDE_RULES.into(),
    };
    let plan = propose_with_origin(
        &fixture,
        restore_edits(&manifest, &baseline).unwrap(),
        None,
        Some(baseline.clone()),
    );
    assert!(
        plan.changes.iter().all(|change| change.layer != claude),
        "{plan:?}"
    );
    apply(&fixture, &plan).unwrap();
    let after = fixture.setup.load().unwrap().unwrap();
    let shared = &baseline
        .rules
        .iter()
        .find(|rule| rule.layer == PersonalRuleLayer::Shared)
        .unwrap()
        .text;
    assert_eq!(&after.master.shared, shared);
    assert_eq!(after.master.overlays.get(CLAUDE_RULES).cloned(), overlay);
    assert!(after.master.kept_own_rule_files.contains(CLAUDE_RULES));
    assert_eq!(claude_bytes(&fixture), kept);
}

#[test]
fn ux_skill_37_its_own_rules_are_neither_shown_nor_changed_here() {
    use wenlan_types::personal_rules::refusal;
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    let manifest = fixture.setup.load().unwrap().unwrap();
    let layer = PersonalRuleLayer::Tool {
        tool: CLAUDE_RULES.into(),
    };
    let shown = show_layer(&manifest, &fixture.setup.home, &layer).unwrap_err();
    assert_eq!(
        shown.to_string(),
        refusal::tool_keeps_own_version("Claude Code", Some("claude-code"))
    );
    assert!(
        shown
            .to_string()
            .contains("`wenlan rules use-shared-again claude-code`"),
        "{shown}"
    );
    let refused = fixture
        .setup
        .prepare_rule_plan(
            &manifest,
            &[PersonalRuleEdit {
                layer,
                text: "Another Claude rule.\n".into(),
                remove: false,
            }],
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .err()
        .expect("refused");
    assert_eq!(
        refused.to_string(),
        refusal::tool_keeps_own_version("Claude Code", Some("claude-code"))
    );
    // A shared edit of a line that file dropped is fine.
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: manifest
                .master
                .shared
                .replace("One rule.", "A different rule."),
            remove: false,
        }],
    );
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    // The plan names the kept tool, so the person and the AI see it is left as it is.
    assert_eq!(plan.kept_tools, vec![CLAUDE_RULES.to_owned()]);
    assert!(!plan.unmanaged_tools.contains(&CLAUDE_RULES.to_owned()));
    apply(&fixture, &plan).unwrap();
}

/// With every tool keeping its own version, an AI working in one of them
/// proposes a shared change: no tool gets it, and the plan still names each
/// kept tool, so neither the person nor the AI reads it as reaching anyone.
#[test]
fn ux_skill_37_a_shared_change_with_every_tool_kept_names_each_kept_tool() {
    use super::super::tests::{review_file, CLAUDE, CODEX};
    use wenlan_types::rulesync::PullbackAction;
    let fixture = adopted_fixture();
    keep_claude_version(&fixture, IMPORT_FILE);
    let card = open_codex_scope_card(&fixture);
    review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(
        PERSONAL_TARGETS
            .iter()
            .all(|target| !manifest.master.delivers_rules(target.id)),
        "every tool keeps its own version: {:?}",
        manifest.master.kept_own_rule_files
    );
    let (claude, codex) = (fixture.text(CLAUDE), fixture.text(CODEX));

    // The proposer, Claude Code, is itself a kept tool.
    let plan = add_shared_line(&fixture, "Reply in English by default.");
    assert_eq!(plan.proposer.as_deref(), Some("claude-code"));
    let mut kept = plan.kept_tools.clone();
    kept.sort();
    assert_eq!(kept, vec!["claudecode".to_owned(), "codexcli".to_owned()]);
    assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    assert!(plan.unmanaged_tools.is_empty(), "{plan:?}");
    assert!(
        plan.changes
            .iter()
            .all(|change| change.affected_tools.is_empty()),
        "{plan:?}"
    );
    apply(&fixture, &plan).unwrap();
    assert_eq!(fixture.text(CLAUDE), claude);
    assert_eq!(fixture.text(CODEX), codex);
}

#[test]
fn an_at_mention_is_a_rule_line() {
    assert!(super::super::holds_rules("@alice reviews every PR\n"));
    assert!(super::super::holds_rules("#hashtag style\n"));
    assert!(!super::super::holds_rules("# Heading\n\n"));
}

#[test]
fn use_in_all_tools_on_a_file_with_no_rules_is_refused_and_keeps_the_shared_rules() {
    use super::super::tests::{pullback_file, review_file, CODEX};
    use wenlan_types::rulesync::PullbackAction;
    let fixture = adopted_fixture();
    let shared = fixture.setup.load().unwrap().unwrap().master.shared;
    fixture.write(CODEX, "Codex only.\n");
    let card = pullback_file(&fixture.sync_with(""), CODEX);
    // The card says so: keeping it leaves the shared rules, and there is no
    // Use in all tools to offer.
    assert_eq!(card.leaves_shared, [CODEX]);
    assert_eq!(card.empties_shared, [CODEX]);
    let queue = super::super::review_list::local_queue(&fixture.setup).unwrap();
    let item = queue.items.iter().find(|item| item.id == card.id).unwrap();
    assert_eq!(
        item.answers,
        [PullbackAction::ToolOnly, PullbackAction::Revert]
    );
    let error = review_file(&fixture, &card, PullbackAction::AllTools, None).unwrap_err();
    assert_eq!(
        error.to_string(),
        wenlan_types::personal_rules::refusal::all_tools_would_empty("Codex")
    );
    assert_eq!(fixture.setup.load().unwrap().unwrap().master.shared, shared);
}

#[test]
fn ux_skill_37_a_scope_card_that_leaves_the_shared_rules_can_put_them_back() {
    use super::super::tests::{review_file, CODEX};
    use wenlan_types::rulesync::PullbackAction;
    let fixture = adopted_fixture();
    let delivered = fixture.text(CODEX);
    let card = open_codex_scope_card(&fixture);
    assert_eq!(card.leaves_shared, [CODEX]);
    assert!(card.empties_shared.is_empty());
    let queue = super::super::review_list::local_queue(&fixture.setup).unwrap();
    let item = queue.items.iter().find(|item| item.id == card.id).unwrap();
    assert_eq!(
        item.answers,
        [
            PullbackAction::ToolOnly,
            PullbackAction::AllTools,
            PullbackAction::Revert
        ]
    );
    review_file(&fixture, &card, PullbackAction::Revert, None).unwrap();
    assert_eq!(fixture.text(CODEX), delivered);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overrides.is_empty());
    assert!(manifest.master.kept_own_rule_files.is_empty());
    assert!(manifest.current_scope_reviews().next().is_none());
    assert!(fixture.sync_with("").proposals.is_empty());

    // A line added on top keeps every shared line: no leaving, no put-back.
    let fixture = adopted_fixture();
    fixture.write(CODEX, &format!("{delivered}A Codex-only rule.\n"));
    let card = super::super::tests::pullback_file(&fixture.sync_with(""), CODEX);
    assert!(card.leaves_shared.is_empty(), "{card:?}");
}

/// A kept file is the person's: restore leaves it as it is, says so, and
/// completes, whether or not its bytes match the saved original.
#[test]
fn ux_skill_37_restore_leaves_a_kept_file_as_it_is_and_completes() {
    use super::super::tests::CLAUDE;
    use wenlan_types::rulesync::RulesSetupCode;
    for text in ["My own Claude rules.\n", IMPORT_FILE] {
        let fixture = adopted_fixture();
        let bytes = keep_claude_version(&fixture, text);
        let report = fixture.setup.restore().unwrap();
        assert!(report.blocked.is_empty(), "{text:?}: {report:?}");
        assert!(
            report.message.contains(&format!(
                "{CLAUDE}: Claude Code keeps its own version, so restore left it as it is."
            )),
            "{report:?}"
        );
        assert_eq!(claude_bytes(&fixture), bytes, "{text:?}");
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(!manifest.adopted);
        assert!(manifest.backup.is_empty(), "{text:?}");
        assert!(manifest.master.kept_own_rule_files.is_empty(), "{text:?}");
        assert_ne!(
            claude_row(&fixture).reason_code,
            Some(RulesSetupCode::RuleFileOwnVersion)
        );
        // Bring in works again and its preview matches what it writes.
        let preview = fixture
            .setup
            .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
            .unwrap();
        fixture
            .setup
            .adopt_using(
                &preview.token,
                fixture_rule_renderer,
                fixture_skill_renderer,
            )
            .unwrap();
        assert!(fixture.setup.load().unwrap().unwrap().adopted, "{text:?}");
    }
}

/// Keep in that tool only on an edit that changes only spacing or a heading
/// keeps the edit: the heading stays as Claude's own line, the spaced line
/// stays as saved, Claude stays managed, and a later shared change reaches it
/// without losing either.
#[test]
fn ux_skill_37_keep_in_that_tool_only_never_drops_a_heading_or_spacing_edit() {
    use super::super::tests::{pullback_file, review_file, CLAUDE};
    use wenlan_types::rulesync::PullbackAction;
    type Edit = (&'static str, fn(&str) -> String, &'static str);
    let edits: [Edit; 2] = [
        (
            "a new heading",
            |text| format!("# My heading\n{text}"),
            "# My heading",
        ),
        (
            "trailing spaces",
            |text| {
                let first = text
                    .lines()
                    .find(|line| super::super::rule_line_layers::rule_line(line).is_some())
                    .unwrap()
                    .to_owned();
                text.replacen(&first, &format!("{first}   "), 1)
            },
            "   \n",
        ),
    ];
    for (name, edit, marker) in edits {
        let fixture = adopted_fixture();
        let saved = edit(&fixture.text(CLAUDE));
        fixture.write(CLAUDE, &saved);
        let card = pullback_file(&fixture.sync_with(""), CLAUDE);
        let answered = review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
        assert!(answered.blocked.is_empty(), "{name}: {answered:?}");
        let written = fixture.text(CLAUDE);
        assert!(
            written.contains(marker),
            "{name}: the edit was dropped: {written:?}"
        );
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(
            !manifest.master.kept_own_rule_files.contains(CLAUDE_RULES),
            "{name}: spacing or a heading does not leave the shared rules"
        );
        assert!(manifest.delivered.contains_key(Path::new(CLAUDE)), "{name}");
        let next = add_shared_line(&fixture, "Run the tests first.");
        assert!(next.blocked_tools.is_empty(), "{name}: {next:?}");
        apply(&fixture, &next).unwrap();
        let written = fixture.text(CLAUDE);
        assert!(
            written.contains("Run the tests first."),
            "{name}: {written}"
        );
        assert!(
            written.contains(marker),
            "{name}: lost after a shared change: {written:?}"
        );
    }
}

/// A tool kept "One rule." with only different spacing. A later rule change
/// that edits or removes that shared line goes through for every tool: the
/// spacing gives way, the tool gets the new shared text, and nothing is
/// refused.
#[test]
fn ux_skill_37_a_spacing_only_version_never_blocks_a_rule_change() {
    use super::super::tests::{pullback_file, review_file, CLAUDE, CODEX};
    use wenlan_types::rulesync::PullbackAction;
    let spacings: [(&str, &str); 2] = [
        ("trailing spaces", "One rule.   "),
        ("an indent", "    One rule."),
    ];
    for (file, tool) in [(CLAUDE, "claudecode"), (CODEX, "codexcli")] {
        for (spacing, spaced) in spacings {
            for remove in [false, true] {
                let name = format!("{tool}, {spacing}, remove={remove}");
                let fixture = adopted_fixture();
                let other = if file == CLAUDE { CODEX } else { CLAUDE };
                fixture.write(file, &fixture.text(file).replacen("One rule.", spaced, 1));
                let card = pullback_file(&fixture.sync_with(""), file);
                review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
                let manifest = fixture.setup.load().unwrap().unwrap();
                assert!(manifest.master.overrides.contains_key(tool), "{name}");
                assert!(manifest.master.kept_own_rule_files.is_empty(), "{name}");

                let shared = if remove {
                    manifest.master.shared.replacen("One rule.\n", "", 1)
                } else {
                    manifest
                        .master
                        .shared
                        .replacen("One rule.", "First rule.", 1)
                };
                assert_ne!(shared, manifest.master.shared, "{name}");
                let plan = propose(
                    &fixture,
                    vec![PersonalRuleEdit {
                        layer: PersonalRuleLayer::Shared,
                        text: shared,
                        remove: false,
                    }],
                );
                assert!(plan.blocked_tools.is_empty(), "{name}: {plan:?}");
                apply(&fixture, &plan).unwrap();
                for path in [file, other] {
                    let written = fixture.text(path);
                    assert!(!written.contains("One rule."), "{name}: {path}: {written}");
                    assert_eq!(written.contains("First rule."), !remove, "{name}: {path}");
                }
                let manifest = fixture.setup.load().unwrap().unwrap();
                assert!(!manifest.master.overrides.contains_key(tool), "{name}");
                assert!(manifest.delivered.contains_key(Path::new(file)), "{name}");
            }
        }
    }
}

/// A version that changes spacing on a shared line and also adds a line of
/// its own is the person's text: a rule change to that shared line never
/// drops it. The change is refused and nothing is lost.
#[test]
fn ux_skill_37_a_spacing_version_with_its_own_line_is_never_dropped() {
    for own in ["My own Claude line.", "## Remember: never push on Friday"] {
        a_spacing_version_with_more_is_never_dropped(own);
    }
}

fn a_spacing_version_with_more_is_never_dropped(own: &str) {
    use super::super::tests::{pullback_file, review_file, CLAUDE};
    use wenlan_types::rulesync::PullbackAction;
    let fixture = adopted_fixture();
    let saved = format!(
        "{}{own}\n",
        fixture
            .text(CLAUDE)
            .replacen("One rule.", "One rule.   ", 1)
    );
    fixture.write(CLAUDE, &saved);
    let card = pullback_file(&fixture.sync_with(""), CLAUDE);
    review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overrides.contains_key(CLAUDE_RULES));
    let kept = fixture.text(CLAUDE);
    assert!(kept.contains(own), "{kept}");

    let refused = fixture.setup.prepare_rule_plan(
        &manifest,
        &[PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: manifest
                .master
                .shared
                .replacen("One rule.", "First rule.", 1),
            remove: false,
        }],
        &crate::skill_grow::tfl(&[]),
        None,
        &fixture_rule_renderer,
    );
    assert!(
        refused.is_err(),
        "the person's own line must not be dropped"
    );
    let after = fixture.setup.load().unwrap().unwrap();
    assert!(after.master.overrides.contains_key(CLAUDE_RULES));
    assert_eq!(fixture.text(CLAUDE), kept);
}

/// A Claude file that holds the shared rules and a line of its own.
fn claude_with_own_line() -> (Fixture, String) {
    use super::super::tests::CLAUDE;
    let fixture = adopted_fixture();
    let delivered = fixture.text(CLAUDE);
    keep_claude_version(&fixture, &format!("{delivered}A Claude-only rule.\n"));
    fixture.sync_with("");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overlays[CLAUDE_RULES].contains("A Claude-only rule."));
    (fixture, delivered)
}

/// Whatever happened to a tool's own lines, a save that drops or changes a
/// shared rule gets the card to keep the tool's own version or put the
/// shared rules back, and the other tools' shared plans still go ahead.
#[test]
fn ux_skill_37_a_tool_with_its_own_lines_gets_the_card_when_shared_rules_go() {
    use super::super::tests::{pullback_file, review_file, CLAUDE, CODEX};
    use wenlan_types::rulesync::PullbackAction;
    let edits: [(&str, Edit); 4] = [
        ("an import line", |_| "@~/.agents/AGENTS.md\n".into()),
        ("an empty file", |_| String::new()),
        ("only its own words", |_| "My own Claude rules.\n".into()),
        ("a reworded shared line, own line dropped", |text| {
            let first = text
                .lines()
                .find(|line| super::super::rule_line_layers::rule_line(line).is_some())
                .unwrap()
                .to_owned();
            text.replace(&first, &format!("{first} Always."))
                .replace("A Claude-only rule.\n", "")
        }),
    ];
    for (name, edit) in edits {
        let (fixture, _) = claude_with_own_line();
        let current = fixture.text(CLAUDE);
        let saved = edit(&current);
        fixture.write(CLAUDE, &saved);
        let report = fixture.sync_with("");
        assert!(
            report
                .blocked_codes
                .iter()
                .all(|notice| notice.code == wenlan_types::rulesync::RulesSetupCode::ReviewNeeded),
            "{name}: {report:?}"
        );
        let card = pullback_file(&report, CLAUDE);
        assert_eq!(card.leaves_shared, [CLAUDE], "{name}: {card:?}");
        let queue = super::super::review_list::local_queue(&fixture.setup).unwrap();
        let item = queue.items.iter().find(|item| item.id == card.id).unwrap();
        assert!(item.answers.contains(&PullbackAction::ToolOnly), "{name}");
        assert!(item.answers.contains(&PullbackAction::Revert), "{name}");

        // Keeping it releases the file, and shared plans reach Codex.
        review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
        assert_eq!(fixture.text(CLAUDE), saved, "{name}");
        let plan = add_shared_line(&fixture, "Run the tests first.");
        assert!(plan.blocked_tools.is_empty(), "{name}: {plan:?}");
        apply(&fixture, &plan).unwrap();
        assert!(
            fixture.text(CODEX).contains("Run the tests first."),
            "{name}"
        );
        assert_eq!(fixture.text(CLAUDE), saved, "{name}");
    }

    // Putting the shared rules back writes them and the own line again.
    let (fixture, _) = claude_with_own_line();
    let current = fixture.text(CLAUDE);
    fixture.write(CLAUDE, "My own Claude rules.\n");
    let card = pullback_file(&fixture.sync_with(""), CLAUDE);
    review_file(&fixture, &card, PullbackAction::Revert, None).unwrap();
    assert_eq!(fixture.text(CLAUDE), current);
}

/// Spacing, indenting and a dropped heading leave every shared rule there.
#[test]
fn ux_skill_37_spacing_and_headings_do_not_leave_the_shared_rules() {
    use super::super::tests::{pullback_file, CLAUDE};
    let edits: [(&str, Edit); 3] = [
        ("trailing spaces", |text| {
            let first = text
                .lines()
                .find(|line| super::super::rule_line_layers::rule_line(line).is_some())
                .unwrap()
                .to_owned();
            text.replacen(&first, &format!("{first}   "), 1)
        }),
        ("an indent", |text| {
            let first = text
                .lines()
                .find(|line| super::super::rule_line_layers::rule_line(line).is_some())
                .unwrap()
                .to_owned();
            text.replacen(&first, &format!("  {first}"), 1)
        }),
        ("a dropped heading", |text| {
            text.lines()
                .filter(|line| !line.starts_with('#'))
                .map(|line| format!("{line}\n"))
                .collect()
        }),
    ];
    for (name, edit) in edits {
        let fixture = adopted_fixture();
        let delivered = fixture.text(CLAUDE);
        let saved = edit(&delivered);
        assert_ne!(saved, delivered, "{name}: the edit changed nothing");
        fixture.write(CLAUDE, &saved);
        let report = fixture.sync_with("");
        if report.proposals.is_empty() {
            continue;
        }
        let card = pullback_file(&report, CLAUDE);
        assert!(card.leaves_shared.is_empty(), "{name}: {card:?}");
    }
}

/// A fixture whose page rules were already moved into Space pages.
fn page_rules_moved_fixture() -> Fixture {
    let fixture = adopted_fixture();
    let generated = ["One rule.".to_string()];
    fixture.sync_generated(&generated);
    let snapshot = PageRuleSnapshot {
        rules: vec![page_rule(&generated[0], "rule-page", 4)],
        ..Default::default()
    };
    let moved = preview_page_move(&fixture, snapshot.clone(), &generated);
    fixture
        .setup
        .apply_plan(
            &moved.id,
            None,
            &crate::skill_grow::tfl(&generated),
            Some(snapshot),
            &fixture_rule_renderer,
        )
        .unwrap();
    fixture
}

/// A confirmed change whose write fails leaves no plan behind. A
/// hand-edited tool no longer fails it: that tool is skipped and listed.
#[test]
fn a_confirmed_page_change_that_fails_leaves_no_plan_behind() {
    let fixture = page_rules_moved_fixture();
    // The render succeeds while the plan is prepared and fails once it is
    // held, when the change is written: the same on every platform.
    let fails_at_commit = |target: &str, source: &str| {
        let (held, _) = load_plans(&fixture.setup)?;
        if held.is_empty() {
            fixture_rule_renderer(target, source)
        } else {
            anyhow::bail!("render failed while writing")
        }
    };
    for _ in 0..3 {
        let confirmed = fixture.setup.change_page_rules(
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            PageChange {
                snapshot: PageRuleSnapshot {
                    rules: vec![preference_rule("Keep commits small.", "mem_small", 1)],
                    ..Default::default()
                },
                remove: BTreeSet::new(),
                confirmed: true,
                proposer: None,
            },
            &fails_at_commit,
        );
        // What was already written ("The page was saved") is put in front
        // by the route (see ran_out_errors_keep_what_was_already_written);
        // here the reason itself comes back, never "nothing changed".
        let error = confirmed.unwrap_err();
        assert!(
            !format!("{error:#}").contains("nothing changed"),
            "{error:#}"
        );
        let (plans, _) = load_plans(&fixture.setup).unwrap();
        assert!(plans.is_empty(), "{:?}", plans.keys());
    }
}

#[test]
fn a_waiting_page_change_whose_page_changed_leaves_with_its_refusal() {
    let fixture = page_rules_moved_fixture();
    let id = fixture
        .setup
        .change_page_rules(
            &crate::skill_grow::tfl(&["One rule.".to_string()]),
            PageChange {
                snapshot: PageRuleSnapshot {
                    rules: vec![preference_rule("Keep commits small.", "mem_small", 1)],
                    ..Default::default()
                },
                remove: BTreeSet::new(),
                confirmed: false,
                proposer: None,
            },
            &fixture_rule_renderer,
        )
        .unwrap()
        .plan_id
        .expect("a waiting card");
    assert_eq!(pending_page_plans(&fixture.setup).unwrap().len(), 1);
    let changed = PlanOutOfDate(PAGE_CHANGED_AFTER_PREVIEW);
    let error = fixture
        .setup
        .settle_plan::<()>(&id, true, Err(changed.into()))
        .unwrap_err();
    assert_eq!(error.to_string(), PAGE_CHANGED_AFTER_PREVIEW);
    assert!(pending_page_plans(&fixture.setup).unwrap().is_empty());
}

fn plan_with_new_shared_rule(fixture: &Fixture) -> Result<()> {
    let manifest = fixture.setup.load().unwrap().unwrap();
    let text = format!("{}New shared.\n", manifest.master.shared);
    fixture
        .setup
        .prepare_rule_plan(
            &manifest,
            &[PersonalRuleEdit {
                layer: PersonalRuleLayer::Shared,
                text,
                remove: false,
            }],
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        )
        .map(|_| ())
}

type Edit = fn(&str) -> String;

fn tool_only_card(fixture: &Fixture, edit: Edit) -> PullbackCard {
    use super::super::tests::CLAUDE;
    fixture.adopt_from_plan();
    fixture.sync_with("");
    fixture.write(CLAUDE, &edit(&fixture.text(CLAUDE)));
    fixture
        .sync_with("")
        .proposals
        .into_iter()
        .find(|card| {
            card.files
                .iter()
                .any(|path| Path::new(path) == Path::new(CLAUDE))
        })
        .expect("a card for the edited file")
}

#[test]
fn ux_skill_33_tool_only_answer_keeps_added_lines_as_the_tools_layer() {
    use super::super::tests::{preview_choice, review_file, CLAUDE};
    fn sorted_lines(text: &str) -> Vec<&str> {
        let mut lines: Vec<_> = text
            .lines()
            .filter(|line| !line.trim().is_empty())
            .collect();
        lines.sort_unstable();
        lines
    }
    // (case, edit, whether the answer moves the added lines)
    let cases: [(&str, Edit, bool); 3] = [
        ("top", |text| format!("Claude extra.\n{text}"), true),
        (
            "between",
            |text| text.replacen("One rule.\n", "One rule.\nClaude extra.\n", 1),
            true,
        ),
        ("end", |text| format!("{text}Claude extra.\n"), false),
    ];
    for (name, edit, moves) in cases {
        let fixture = Fixture::new();
        let card = tool_only_card(&fixture, edit);
        let written = fixture.text(CLAUDE);
        let preview = preview_choice(&fixture, &card, PullbackAction::ToolOnly, None);
        let notice = preview.plan_codes.iter().any(|notice| {
            notice.code == wenlan_types::rulesync::RulesSetupCode::ToolOnlyMovesLines
        });
        assert_eq!(notice, moves, "{name}: {preview:?}");
        assert_eq!(
            preview.plan.contains("move below the shared rules"),
            moves,
            "{name}"
        );
        review_file(&fixture, &card, PullbackAction::ToolOnly, None).unwrap();
        // Every line the person wrote is still in the file; only a line
        // the card said would move has moved.
        let kept = fixture.text(CLAUDE);
        assert_eq!(
            sorted_lines(&kept),
            sorted_lines(&written),
            "{name}: {kept:?}"
        );
        if !moves {
            assert_eq!(kept, written, "{name}");
        }
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(manifest.master.overrides.is_empty(), "{name}");
        let overlay = &manifest.master.overlays[CLAUDE_RULES];
        assert!(overlay.contains("Claude extra.\n"), "{name}: {overlay:?}");
        assert!(overlay.contains("Claude only."), "{name}: {overlay:?}");
        let layer = PersonalRuleLayer::Tool {
            tool: CLAUDE_RULES.into(),
        };
        show_layer(&manifest, &fixture.setup.home, &layer).unwrap();
        plan_with_new_shared_rule(&fixture).unwrap();
        let file = fixture.text(CLAUDE);
        assert!(fixture.sync_with("").written.is_empty(), "{name}");
        assert_eq!(fixture.text(CLAUDE), file, "{name}");
    }
}

/// A tool keeps its own edit of a shared line when the person answers its
/// card "Keep in <tool> only". A shared change to that line is refused with a
/// fixed reason that names every such tool and a step only the person takes;
/// taking that step clears it.
#[test]
fn ux_skill_37_a_shared_change_over_a_tool_edit_names_the_tool() {
    use super::super::tests::{pullback_file, review_file, CLAUDE, CODEX};
    use wenlan_types::personal_rules::refusal;
    use wenlan_types::rulesync::PullbackAction;
    let keep = |fixture: &Fixture, path: &str, from: &str, to: &str| {
        fixture.write(path, &fixture.text(path).replacen(from, to, 1));
        let card = pullback_file(&fixture.sync_with(""), path);
        let answered = review_file(fixture, &card, PullbackAction::ToolOnly, None).unwrap();
        assert!(answered.blocked.is_empty(), "{answered:?}");
    };
    let propose_heading = |fixture: &Fixture| {
        // A real load, as the daemon does before every plan.
        fixture.sync_with("");
        let manifest = fixture.setup.load().unwrap().unwrap();
        let edits = canonical_edits(vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: manifest
                .master
                .shared
                .replacen("# Shared\n", "# Shared rules\n", 1),
            remove: false,
        }])
        .unwrap();
        fixture
            .setup
            .prepare_rule_plan(
                &manifest,
                &edits,
                &crate::skill_grow::tfl(&[]),
                Some("claude-code".into()),
                &fixture_rule_renderer,
            )
            .map(|prepared| prepared.plan)
    };
    for tools in [vec![CODEX], vec![CODEX, CLAUDE]] {
        let fixture = adopted_fixture();
        for path in &tools {
            keep(&fixture, path, "# Shared\n", "# My heading\n");
        }
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert_eq!(
            manifest.master.overrides.len(),
            tools.len(),
            "the kept edit stays the tool's own: {:?}",
            manifest.master
        );
        assert!(manifest.master.kept_own_rule_files.is_empty());
        let error = propose_heading(&fixture)
            .map(|_| ())
            .expect_err("the same line cannot be merged")
            .to_string();
        let names: &[&str] = if tools.len() == 1 {
            &["Codex"]
        } else {
            &["Claude Code", "Codex"]
        };
        assert_eq!(error, refusal::same_lines_as_tool_edit(names));
        assert!(refusal::is_fixed(&error));
        // It reaches the AI tool that proposed the change: the step is the
        // person's, never the AI's.
        assert!(error.contains("Only the person, not an AI tool"), "{error}");
        for name in names {
            assert!(error.contains(name), "{error}");
        }
        // The step it names clears it: the line put back, with nothing asked.
        for path in &tools {
            let text = fixture.text(path);
            fixture.write(path, &text.replacen("# My heading\n", "# Shared\n", 1));
        }
        assert!(fixture.sync_with("").proposals.is_empty());
        let plan = propose_heading(&fixture).unwrap();
        assert!(plan.blocked_tools.is_empty(), "{plan:?}");
    }
}

/// UX-CHAT-17: the page move waiting for the person, as the AI tool sees it.
fn ai_tool_page_move(fixture: &Fixture) -> (PersonalRulePlan, PageRuleSnapshot, Vec<String>) {
    let generated: Vec<String> = vec!["One rule.".into(), "Check the original receipt.".into()];
    fixture.sync_generated(&generated);
    let snapshot = PageRuleSnapshot {
        rules: vec![
            page_rule(&generated[0], "rule-page", 4),
            page_rule(&generated[1], "rule-page", 7),
        ],
        revisions: BTreeMap::from([("rule-page".into(), 3)]),
        ..Default::default()
    };
    let plan = preview_page_move(fixture, snapshot.clone(), &generated);
    (plan, snapshot, generated)
}

fn ai_tool_answer(plan: &PersonalRulePlan) -> AiToolAnswerRequest {
    AiToolAnswerRequest {
        plan_id: plan.id.clone(),
        fingerprint: ai_tool::fingerprint(plan).unwrap(),
        source: wenlan_types::personal_rules::AiToolAnswerSource::HostPrompt,
    }
}

/// UX-RULE-SHARE-1: only the person's yes in Wenlan itself (the apply
/// route, which refuses AI callers) changes the team's copies; a yes the AI
/// tool relayed never does.
#[test]
fn ux_rule_share_1_only_a_yes_in_wenlan_changes_the_team_copy() {
    assert!(super::Answer::default().changes_team());
    let in_wenlan = super::Answer {
        with_also: true,
        via: None,
    };
    assert!(in_wenlan.changes_team());
    let in_ai_tool = super::Answer {
        with_also: true,
        via: Some(AnsweredVia::AiTool),
    };
    assert!(!in_ai_tool.changes_team());
}

/// UX-RULE-SHARE-1: an edit in a tool's file, answered with Use in all tools,
/// hands the team step the shared rules before and after it, also when the
/// tool files could not be updated after the change was saved. Kept in its
/// tool, or put back, it changes no shared rule, so no team copy either.
#[test]
fn ux_rule_share_1_a_tool_edit_used_in_all_tools_reaches_the_team_step() {
    use wenlan_types::rulesync::{PullbackAction, PullbackDecision};

    let review = |action, sync_fails: bool| {
        let fixture = adopted_fixture();
        let edited = fixture
            .text(CLAUDE)
            .replace("One rule.", "One better rule.");
        fixture.write(CLAUDE, &edited);
        let card = fixture.sync_with("").proposals.remove(0);
        let decision = PullbackDecision {
            id: card.id,
            action,
            file: None,
        };
        let (reviewed, (before, after)) = around_shared(&fixture.setup, || {
            fixture.setup.review_using(&decision, |root, manifest| {
                anyhow::ensure!(!sync_fails, "the tool files could not be updated");
                fixture.sync_review(root, manifest)
            })
        });
        assert_eq!(reviewed.is_err(), sync_fails, "{reviewed:?}");
        (before.unwrap(), after.unwrap())
    };
    for sync_fails in [false, true] {
        let (before, after) = review(PullbackAction::AllTools, sync_fails);
        assert!(before.contains("One rule."), "{before}");
        assert!(after.contains("One better rule."), "{after}");
        assert!(!after.contains("One rule."), "{after}");
    }
    for action in [PullbackAction::ToolOnly, PullbackAction::Revert] {
        let (before, after) = review(action, false);
        assert_eq!(before, after, "{action:?}");
    }
}

/// UX-CHAT-17: a yes relayed from the AI tool applies the page move through
/// the person's own apply, is recorded as answered in the AI tool, and
/// counts once.
#[test]
fn ux_chat_17_ai_tool_answer_applies_once_and_records_answered_via() {
    let fixture = adopted_fixture();
    let (plan, snapshot, generated) = ai_tool_page_move(&fixture);
    let listed = ai_tool::relayable_plans(&fixture.setup, false).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, plan.id);
    assert_eq!(listed[0].rule_count, 2);
    assert_eq!(listed[0].kind, AiToolPlanKind::SyncOffer);
    assert!(listed[0].changes.is_empty());
    assert_eq!(listed[0].expires_at, plan.expires_at);
    assert!(!listed[0].tools.is_empty(), "{listed:?}");
    assert!(listed[0].tools.iter().all(|tool| !tool.contains('/')));
    assert_eq!(listed[0].fingerprint, ai_tool::fingerprint(&plan).unwrap());
    assert_eq!(listed[0].fingerprint.len(), 64);

    let request = ai_tool_answer(&plan);
    let shown = ai_tool::shown_plan(&fixture.setup, &request).unwrap();
    assert_eq!(shown, plan);
    // The card's button answers Wenlan's own offer too.
    let mut pressed = request.clone();
    pressed.source = wenlan_types::personal_rules::AiToolAnswerSource::CardButton;
    assert_eq!(ai_tool::shown_plan(&fixture.setup, &pressed).unwrap(), plan);
    let version = fixture
        .setup
        .apply_plan_answered(
            &shown.id,
            Some(&shown),
            &crate::skill_grow::tfl(&generated),
            Some(snapshot),
            super::Answer {
                with_also: true,
                via: Some(AnsweredVia::AiTool),
            },
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(version.summary.cause, MERGE_CAUSE);
    assert_eq!(version.summary.confirmer.as_deref(), Some("person"));
    assert_eq!(version.summary.answered_via, Some(AnsweredVia::AiTool));
    assert_eq!(
        serde_json::to_value(&version.summary).unwrap()["answered_via"],
        "ai_tool"
    );
    assert_eq!(AnsweredVia::AiTool.label(), "answered in the AI tool");
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(manifest.page_rules, PageRulesState::Merged);
    let stored = read_version(&fixture.setup, &manifest, &version.summary.id).unwrap();
    assert_eq!(stored.summary.answered_via, Some(AnsweredVia::AiTool));

    // The plan is gone: a second answer is refused and changes nothing.
    let after = std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap();
    let again = ai_tool::shown_plan(&fixture.setup, &request).unwrap_err();
    assert!(matches!(again, ServerError::NotFound(_)), "{again}");
    assert!(ai_tool::relayable_plans(&fixture.setup, false)
        .unwrap()
        .is_empty());
    assert_eq!(
        std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap(),
        after
    );
}

/// UX-CHAT-17: a wrong fingerprint, an unknown id and an expired plan are
/// refused, and the plan keeps waiting where it still can.
#[test]
fn ux_chat_17_ai_tool_answer_refuses_wrong_fingerprint_unknown_and_expired() {
    let fixture = adopted_fixture();
    let (plan, _, _) = ai_tool_page_move(&fixture);
    let before = std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap();

    let mut wrong = ai_tool_answer(&plan);
    wrong.fingerprint = "0".repeat(64);
    let error = ai_tool::shown_plan(&fixture.setup, &wrong).unwrap_err();
    assert!(matches!(error, ServerError::Conflict(_)), "{error}");
    assert_eq!(
        ai_tool::relayable_plans(&fixture.setup, false)
            .unwrap()
            .len(),
        1
    );

    for id in [Uuid::new_v4().simple().to_string(), "not-a-plan".into()] {
        let unknown = AiToolAnswerRequest {
            plan_id: id,
            fingerprint: ai_tool::fingerprint(&plan).unwrap(),
            source: Default::default(),
        };
        let error = ai_tool::shown_plan(&fixture.setup, &unknown).unwrap_err();
        assert!(matches!(error, ServerError::NotFound(_)), "{error}");
    }

    let plans_file = fixture.setup.data.join(PLANS_FILE);
    let mut plans: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&plans_file).unwrap()).unwrap();
    plans[&plan.id]["response"]["expires_at"] = 1.into();
    std::fs::write(&plans_file, serde_json::to_vec(&plans).unwrap()).unwrap();
    let error = ai_tool::shown_plan(&fixture.setup, &ai_tool_answer(&plan)).unwrap_err();
    assert!(matches!(error, ServerError::NotFound(_)), "{error}");
    assert!(ai_tool::relayable_plans(&fixture.setup, false)
        .unwrap()
        .is_empty());
    assert_eq!(
        std::fs::read(fixture.setup.data.join(storage::MANIFEST)).unwrap(),
        before
    );
}

/// UX-CHAT-19: a small change an AI tool proposed is listed for the AI tool
/// with every change, and a yes bound to its fingerprint applies it once,
/// recorded as answered in the AI tool.
#[test]
fn ux_chat_19_ai_tool_lists_and_applies_a_small_proposed_change() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let listed = ai_tool::relayable_plans(&fixture.setup, false).unwrap();
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].id, plan.id);
    assert_eq!(listed[0].kind, AiToolPlanKind::Change);
    assert_eq!(listed[0].changes, plan.changes);
    assert_eq!(listed[0].rule_count, plan.changes.len());
    assert_eq!(listed[0].fingerprint, ai_tool::fingerprint(&plan).unwrap());
    let shown_lines = listed[0].changes[0].shown_lines().unwrap();
    assert!(
        shown_lines.contains(&wenlan_types::personal_rules::ShownRuleLine::Added(
            "Added shared rule."
        )),
        "{shown_lines:?}"
    );

    // The card's button, or an answer that names no source, never answers it.
    let mut pressed = ai_tool_answer(&plan);
    pressed.source = wenlan_types::personal_rules::AiToolAnswerSource::CardButton;
    let error = ai_tool::shown_plan(&fixture.setup, &pressed).unwrap_err();
    assert!(matches!(error, ServerError::ValidationError(_)), "{error}");
    let unnamed: AiToolAnswerRequest = serde_json::from_value(serde_json::json!({
        "plan_id": plan.id,
        "fingerprint": listed[0].fingerprint,
    }))
    .unwrap();
    assert!(ai_tool::shown_plan(&fixture.setup, &unnamed).is_err());

    let request = ai_tool_answer(&plan);
    let shown = ai_tool::shown_plan(&fixture.setup, &request).unwrap();
    assert_eq!(shown, plan);
    let version = fixture
        .setup
        .apply_plan_answered(
            &shown.id,
            Some(&shown),
            &crate::skill_grow::tfl(&[]),
            None,
            super::Answer {
                with_also: true,
                via: Some(AnsweredVia::AiTool),
            },
            &fixture_rule_renderer,
        )
        .unwrap();
    assert_eq!(version.summary.answered_via, Some(AnsweredVia::AiTool));
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.shared.contains("Added shared rule."));
    // Counts once.
    let again = ai_tool::shown_plan(&fixture.setup, &request).unwrap_err();
    assert!(matches!(again, ServerError::NotFound(_)), "{again}");
    // A second yes on another screen hears that it was answered, not that
    // the change has to be made again.
    let second = apply(&fixture, &plan).unwrap_err().to_string();
    assert!(second.contains("already answered"), "{second}");
}

/// UX-CHAT-19: a restore, a change that would replace newer lines, a change
/// that drops a heading are answered in Wenlan only, and stay waiting there.
/// One too long to read in one question box goes only to a caller that asks
/// with its summary (UX-CHAT-34).
#[test]
fn ux_chat_19_ai_tool_cannot_answer_a_restore_or_a_conflict_and_sums_up_a_long_change() {
    let in_wenlan_only = |fixture: &Fixture, plan: &PersonalRulePlan| {
        assert!(
            ai_tool::relayable_plans(&fixture.setup, true)
                .unwrap()
                .iter()
                .all(|listed| listed.id != plan.id),
            "{plan:?}"
        );
        let error = ai_tool::shown_plan(&fixture.setup, &ai_tool_answer(plan)).unwrap_err();
        assert!(matches!(error, ServerError::ValidationError(_)), "{error}");
        assert!(error.to_string().contains("answer it in Wenlan"), "{error}");
        assert!(find_plan(&fixture.setup, &plan.id, false).is_ok());
    };

    // A restore.
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    apply(&fixture, &propose(&fixture, edits)).unwrap();
    let changed = fixture.setup.load().unwrap().unwrap();
    let baseline =
        read_version(&fixture.setup, &changed, &changed.personal_rule_history[0]).unwrap();
    let restore = propose_with_origin(
        &fixture,
        restore_edits(&changed, &baseline).unwrap(),
        None,
        Some(baseline),
    );
    in_wenlan_only(&fixture, &restore);

    // Too long to read whole.
    let fixture = adopted_fixture();
    let shared = fixture.setup.load().unwrap().unwrap().master.shared;
    let long = format!("{shared}{}", "- Read every line.\n".repeat(300));
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: long,
            remove: false,
        }],
    );
    // It could be shown; it is only too long to read whole.
    assert!(plan
        .changes
        .iter()
        .all(|change| change.shown_lines().is_some()));
    let sent = |with_long| {
        let listed = ai_tool::relayable_plans(&fixture.setup, with_long).unwrap();
        listed.iter().any(|one| one.id == plan.id)
    };
    assert!(sent(true) && !sent(false));
    let unshown = |with_long| {
        ai_tool::unshown_plans(&fixture.setup, with_long)
            .unwrap()
            .len()
    };
    assert_eq!((unshown(false), unshown(true)), (1, 0));
    let shown = ai_tool::shown_plan(&fixture.setup, &ai_tool_answer(&plan)).unwrap();
    assert_eq!(shown.id, plan.id);

    // A change that puts in a heading: the rules below it change meaning.
    let fixture = adopted_fixture();
    let shared = fixture.setup.load().unwrap().unwrap().master.shared;
    let plan = propose(
        &fixture,
        vec![PersonalRuleEdit {
            layer: PersonalRuleLayer::Shared,
            text: format!("## Never\n{shared}"),
            remove: false,
        }],
    );
    in_wenlan_only(&fixture, &plan);

    // A change that would replace newer lines.
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let plan = propose(&fixture, edits);
    let plans_file = fixture.setup.data.join(PLANS_FILE);
    let mut plans: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&plans_file).unwrap()).unwrap();
    plans[&plan.id]["response"]["base_conflict"] = true.into();
    std::fs::write(&plans_file, serde_json::to_vec(&plans).unwrap()).unwrap();
    let held = find_plan(&fixture.setup, &plan.id, false).unwrap().response;
    in_wenlan_only(&fixture, &held);

    // A change that drops the old heading.
    let (fixture, _) = merged_with_old_heading();
    let plan = heading_drop_plan(&fixture);
    in_wenlan_only(&fixture, &plan);
}

/// UX-CHAT-17: only `wenlan-mcp` on this computer gets past the door: the
/// AI-tool marker once, a loopback peer, a loopback bind, and no browser,
/// proxy or team-gate header.
#[test]
fn ux_chat_17_ai_tool_routes_refuse_everyone_but_the_local_mcp_server() {
    use crate::security::BindScope;
    use wenlan_types::requests::{CALLER_HEADER, MCP_CALLER_VALUE, PERSON_CALLER_VALUE};

    let loopback: Option<std::net::SocketAddr> = Some("127.0.0.1:50000".parse().unwrap());
    let mcp = || {
        let mut headers = HeaderMap::new();
        headers.insert(CALLER_HEADER, MCP_CALLER_VALUE.parse().unwrap());
        headers.insert("x-agent-name", "codex".parse().unwrap());
        headers
    };
    let check = |headers: &HeaderMap, peer, bind| ai_tool::require_ai_tool(headers, peer, bind);
    assert!(check(&mcp(), loopback, BindScope::Unset).is_ok());
    assert!(check(&mcp(), loopback, BindScope::Loopback).is_ok());
    assert!(check(
        &mcp(),
        Some("[::1]:50000".parse().unwrap()),
        BindScope::Unset
    )
    .is_ok());

    let refused = |headers: &HeaderMap, peer, bind| {
        let error = check(headers, peer, bind).unwrap_err();
        assert!(
            error.to_string().contains("Only the person's AI tool"),
            "{error}"
        );
    };
    // No caller, the person's marker, a second marker, another value.
    refused(&HeaderMap::new(), loopback, BindScope::Unset);
    let mut person = HeaderMap::new();
    person.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
    refused(&person, loopback, BindScope::Unset);
    let mut twice = mcp();
    twice.append(CALLER_HEADER, MCP_CALLER_VALUE.parse().unwrap());
    refused(&twice, loopback, BindScope::Unset);
    let mut both = mcp();
    both.append(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
    refused(&both, loopback, BindScope::Unset);
    // Not this computer: no peer, a remote peer, an exposed bind.
    refused(&mcp(), None, BindScope::Unset);
    refused(
        &mcp(),
        Some("192.168.1.20:50000".parse().unwrap()),
        BindScope::Unset,
    );
    refused(&mcp(), loopback, BindScope::External);
    refused(&mcp(), loopback, BindScope::Unparseable);
    // Forwarded by a browser, a proxy or the team gate.
    for header in [
        "origin",
        "sec-fetch-site",
        "forwarded",
        "x-forwarded-for",
        "x-forwarded-host",
        "x-real-ip",
        "cf-connecting-ip",
        crate::team_actor::SECRET_HEADER,
    ] {
        let mut headers = mcp();
        headers.insert(header, "x".parse().unwrap());
        refused(&headers, loopback, BindScope::Unset);
    }
}

/// UX-CHAT-17: the routes are wired behind the door. Through the daemon's
/// own router, a request without a loopback peer, or with the person's
/// marker and key, is refused before any plan is read.
#[tokio::test]
async fn ux_chat_17_router_refuses_ai_tool_answers_without_the_local_mcp_server() {
    use axum::body::Body;
    use axum::extract::connect_info::ConnectInfo;
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;
    use wenlan_types::requests::{
        CALLER_HEADER, MCP_CALLER_VALUE, PERSON_CALLER_VALUE, PERSON_KEY_HEADER,
    };

    let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
    let body = serde_json::json!({
        "plan_id": Uuid::new_v4().simple().to_string(),
        "fingerprint": "0".repeat(64),
    })
    .to_string();
    let peer = ConnectInfo::<std::net::SocketAddr>("127.0.0.1:50000".parse().unwrap());
    let cases: [(&str, &str, Option<&str>, bool); 3] = [
        ("POST", MCP_CALLER_VALUE, None, false),
        ("GET", MCP_CALLER_VALUE, None, false),
        (
            "POST",
            PERSON_CALLER_VALUE,
            Some(crate::person_key::test_key()),
            true,
        ),
    ];
    for (method, caller, key, with_peer) in cases {
        let uri = if method == "GET" {
            "/api/rules/personal/ai-tool/waiting"
        } else {
            "/api/rules/personal/ai-tool/answer"
        };
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json")
            .header(CALLER_HEADER, caller);
        if let Some(key) = key {
            request = request.header(PERSON_KEY_HEADER, key);
        }
        let mut request = request
            .body(Body::from(if method == "GET" {
                String::new()
            } else {
                body.clone()
            }))
            .unwrap();
        if with_peer {
            request.extensions_mut().insert(peer);
        }
        let response = crate::router::build_router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            answer["error"]
                .as_str()
                .unwrap_or_default()
                .contains("Only the person's AI tool"),
            "{method} {caller}: {answer}"
        );
    }
}

/// UX-CHAT-29: the same door guards the Undo on a card.
#[tokio::test]
async fn ux_chat_29_router_refuses_an_undo_without_the_local_mcp_server() {
    use axum::body::Body;
    use axum::extract::connect_info::ConnectInfo;
    use axum::http::Request as HttpRequest;
    use tower::ServiceExt;
    use wenlan_types::requests::{
        CALLER_HEADER, MCP_CALLER_VALUE, PERSON_CALLER_VALUE, PERSON_KEY_HEADER,
    };

    let state = std::sync::Arc::new(tokio::sync::RwLock::new(crate::state::ServerState::new()));
    let peer = ConnectInfo::<std::net::SocketAddr>("127.0.0.1:50000".parse().unwrap());
    for (caller, by_person) in [(MCP_CALLER_VALUE, false), (PERSON_CALLER_VALUE, true)] {
        let mut request = HttpRequest::builder()
            .method("POST")
            .uri("/api/rules/personal/ai-tool/undo")
            .header("content-type", "application/json")
            .header(CALLER_HEADER, caller);
        if by_person {
            request = request.header(PERSON_KEY_HEADER, crate::person_key::test_key());
        }
        let undo = serde_json::json!({"kind": "rule_change", "code": "he3sjn"}).to_string();
        let mut request = request.body(Body::from(undo)).unwrap();
        if by_person {
            request.extensions_mut().insert(peer);
        }
        let response = crate::router::build_router(state.clone())
            .oneshot(request)
            .await
            .unwrap();
        assert_eq!(
            response.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        let bytes = axum::body::to_bytes(response.into_body(), 64 * 1024)
            .await
            .unwrap();
        let answer: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert!(
            answer["error"]
                .as_str()
                .unwrap_or_default()
                .contains("Only the person's AI tool"),
            "{caller}: {answer}"
        );
    }
}

/// UX-SKILL-39: a `wenlan-mcp` from before `skipped_tools` refuses unknown
/// fields, so the waiting list leaves them out unless the caller asks; and a
/// plan no tool would get is never offered.
#[test]
fn ux_skill_39_waiting_list_suits_an_older_wenlan_mcp() {
    use wenlan_types::personal_rules::AiToolWaitingPlan;
    /// The waiting plan as a `wenlan-mcp` from before skipped tools reads it.
    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct OlderPlan {
        id: String,
        expires_at: i64,
        rule_count: usize,
        tools: Vec<String>,
        fingerprint: String,
    }
    let plan = |tools: &[&str], skipped: &[&str]| AiToolWaitingPlan {
        id: format!("plan-{}", tools.len()),
        expires_at: 1,
        rule_count: 2,
        tools: tools.iter().map(|tool| (*tool).to_owned()).collect(),
        fingerprint: "0".repeat(64),
        skipped_tools: skipped.iter().map(|tool| (*tool).to_owned()).collect(),
        left_out_tools: None,
        kind: Default::default(),
        changes: Vec::new(),
        also_does: Vec::new(),
        proposed_by: None,
    };
    let plans = vec![
        plan(&["Claude Code"], &["Codex"]),
        plan(&[], &["Codex"]),
        plan(&[], &[]),
        AiToolWaitingPlan {
            id: "proposed".into(),
            kind: AiToolPlanKind::Change,
            proposed_by: Some("claude-code".into()),
            ..plan(&["Claude Code"], &[])
        },
        // UX-SKILL-40: a plan with "Also does" steps goes only to a caller
        // that shows them.
        AiToolWaitingPlan {
            id: "with-steps".into(),
            also_does: vec![
                "Codex: puts back .codex/AGENTS.md (it was removed outside Wenlan)".into(),
            ],
            ..plan(&["Claude Code", "Codex"], &[])
        },
    ];

    // An older wenlan-mcp would take a proposed change for the sync offer:
    // it gets none, and reads the rest.
    let older = ai_tool::for_caller(plans.clone(), &ai_tool::WaitingQuery::default());
    assert_eq!(older.len(), 2, "the plan that skips every tool is left out");
    assert!(older
        .iter()
        .all(|plan| plan.kind == AiToolPlanKind::SyncOffer));
    let body = serde_json::to_vec(&older).unwrap();
    let parsed: Vec<OlderPlan> = serde_json::from_slice(&body).expect("an older client parses it");
    assert_eq!(parsed[0].tools, ["Claude Code"]);

    let all = ai_tool::WaitingQuery {
        with_skipped: true,
        with_changes: true,
        with_also: true,
        with_kept_blanks: true,
        with_proposer: true,
        with_unshown: false,
        with_long: false,
    };
    // A client from before `proposed_by` refuses it, so it is left out.
    let before_proposer = ai_tool::WaitingQuery {
        with_proposer: false,
        ..all
    };
    assert_eq!(
        ai_tool::for_caller(plans.clone(), &before_proposer)[2].proposed_by,
        None
    );
    let newer = ai_tool::for_caller(plans, &all);
    assert_eq!(newer[2].proposed_by.as_deref(), Some("claude-code"));
    assert_eq!(newer.len(), 4);
    assert_eq!(newer[3].also_does.len(), 1);
    assert_eq!(newer[2].kind, AiToolPlanKind::Change);
    assert_eq!(newer[0].skipped_tools, ["Codex"]);
    assert!(
        serde_json::from_slice::<Vec<OlderPlan>>(&serde_json::to_vec(&newer).unwrap()).is_err()
    );
}

#[test]
fn ux_chat_19_only_clients_that_show_kept_blanks_get_the_whole_plan() {
    let fixture = adopted_fixture();
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    propose(&fixture, edits);
    let mut listed = ai_tool::relayable_plans(&fixture.setup, false).unwrap();
    assert_eq!(listed[0].changes.len(), 2);
    let old = ai_tool::WaitingQuery {
        with_skipped: true,
        with_changes: true,
        with_also: true,
        ..Default::default()
    };
    assert_eq!(ai_tool::for_caller(listed.clone(), &old).len(), 1);
    let change = &mut listed[0].changes[1];
    change.before = "Intro.\n\nOld rule.\n".into();
    change.after = "Intro.\n\nNew rule.\n".into();
    assert!(change.shown_lines().is_some());
    assert!(ai_tool::for_caller(listed.clone(), &old).is_empty());
    let current = ai_tool::WaitingQuery {
        with_kept_blanks: true,
        with_proposer: true,
        ..old
    };
    assert_eq!(ai_tool::for_caller(listed.clone(), &current), listed);
}

/// What the question box can't show is still told as waiting, with nothing an
/// answer could use.
#[test]
fn ux_chat_23_a_change_the_box_cannot_show_is_listed_without_its_text() {
    let fixture = adopted_fixture();
    let whole = |text: &str| PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: text.into(),
        remove: false,
    };
    let (edits, _, _) = shared_and_claude_edits(&fixture);
    let small = propose(&fixture, edits);
    assert!(ai_tool::unshown_plans(&fixture.setup, false)
        .unwrap()
        .is_empty());
    let headed = propose_with_origin(
        &fixture,
        vec![whole("# New heading\n- Rule.\n")],
        Some("codex".into()),
        None,
    );
    let shown = ai_tool::relayable_plans(&fixture.setup, false).unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].id, small.id);
    let unshown = ai_tool::unshown_plans(&fixture.setup, false).unwrap();
    assert_eq!(unshown.len(), 1);
    assert_eq!(unshown[0].id, headed.id);
    assert!(unshown[0].changes.is_empty() && unshown[0].fingerprint.is_empty());
    let answer = AiToolAnswerRequest {
        plan_id: headed.id,
        fingerprint: String::new(),
        source: wenlan_types::personal_rules::AiToolAnswerSource::HostPrompt,
    };
    assert!(ai_tool::shown_plan(&fixture.setup, &answer).is_err());
}

/// A rules step held by another one refuses with a clear reason once the
/// wait has passed, instead of waiting on with no answer.
#[test]
fn a_rules_step_refuses_when_another_one_holds_the_lock() {
    let fixture = adopted_fixture();
    let _held = fixture.setup.lock().unwrap();
    let second = fixture
        .setup
        .data_files()
        .unwrap()
        .open_private_lock()
        .unwrap();
    let started = std::time::Instant::now();
    // The cleanup every rules step begins with never waits for the rules,
    // so a proposal reaches its own short wait and not a long one.
    fixture.setup.cleanup_key_temps_on_entry().unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
    let error = super::super::lock_within(&second, Duration::from_millis(200)).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(5));
    match server_error(error) {
        ServerError::Conflict(reason) => assert_eq!(reason, refusal::RULES_BUSY),
        other => panic!("{other:?}"),
    }
    drop(_held);
    super::super::lock_within(&second, Duration::from_millis(200)).unwrap();
}

/// A propose whose library read cannot start (here the state is held for
/// writing) refuses within the wait instead of holding the call open.
#[tokio::test]
async fn a_propose_refuses_when_the_library_cannot_be_read_in_time() {
    let state = std::sync::Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    ));
    let _busy = state.write().await;
    let started = std::time::Instant::now();
    let refused = tool_lines_within(&state, Duration::from_millis(200)).await;
    assert!(started.elapsed() < Duration::from_secs(5));
    match refused {
        Err(ServerError::Conflict(reason)) => assert_eq!(reason, refusal::RULES_BUSY),
        other => panic!("{other:?}"),
    }
    assert!(refusal::is_fixed(refusal::RULES_BUSY));
    assert!(refusal::is_fixed(refusal::RENDER_TOO_SLOW));
}

/// A wait or render that ran out reads "nothing changed" only when nothing
/// had been written: with a step's context in front (a saved page), the
/// error keeps that context and never claims nothing changed. A propose
/// or preview, which writes no rule, always gets the fixed words.
#[test]
fn ran_out_errors_keep_what_was_already_written() {
    use wenlan_core::rulesync_renderer::RenderTooSlow;
    let conflict = |error: ServerError| match error {
        ServerError::Conflict(reason) => reason,
        other => panic!("{other:?}"),
    };

    assert_eq!(
        conflict(server_error(RenderTooSlow.into())),
        refusal::RENDER_TOO_SLOW
    );
    assert_eq!(
        conflict(server_error(super::super::RulesBusy.into())),
        refusal::RULES_BUSY
    );

    for error in [
        anyhow::Error::new(RenderTooSlow).context(PAGE_SAVED),
        anyhow::Error::new(super::super::RulesBusy).context(PAGE_SAVED),
    ] {
        let reason = conflict(server_error(error));
        assert!(reason.starts_with(PAGE_SAVED), "{reason}");
        assert!(!reason.contains("nothing changed"), "{reason}");
    }

    let deep = anyhow::Error::new(RenderTooSlow).context("render the Claude rules");
    assert_eq!(conflict(preview_error(deep)), refusal::RENDER_TOO_SLOW);

    let reason = conflict(after_write(
        ServerError::Conflict(refusal::RULES_BUSY.to_owned()),
        PAGE_SAVED,
    ));
    assert!(reason.starts_with(PAGE_SAVED), "{reason}");
    assert!(!reason.contains("nothing changed"), "{reason}");
}

/// A tool that asks again for the same change on the same rules (a retry
/// after its call stopped waiting) gets the plan it already has.
#[test]
fn the_same_proposal_again_returns_the_held_plan() {
    let fixture = adopted_fixture();
    let first = propose(&fixture, shared_and_claude_edits(&fixture).0);
    let again = propose(&fixture, shared_and_claude_edits(&fixture).0);
    assert_eq!(first.id, again.id);
    let other = propose_with_origin(
        &fixture,
        shared_and_claude_edits(&fixture).0,
        Some("codex".into()),
        None,
    );
    assert_ne!(first.id, other.id);
    // The same changes as a restore are a different request: never the
    // edit's plan, whose confirm would not record the restore.
    let restore = wenlan_types::personal_rules::PersonalRuleVersion {
        summary: wenlan_types::personal_rules::PersonalRuleVersionSummary {
            id: "v1".into(),
            time: None,
            cause: "edit".into(),
            description: None,
            author: None,
            proposer: None,
            confirmer: None,
            answered_via: None,
            plan_id: None,
            layers: Vec::new(),
        },
        rules: Vec::new(),
        team: Vec::new(),
    };
    let restored = propose_with_origin(
        &fixture,
        shared_and_claude_edits(&fixture).0,
        Some("claude-code".into()),
        Some(restore.clone()),
    );
    assert_ne!(first.id, restored.id);
    let restored_again = propose_with_origin(
        &fixture,
        shared_and_claude_edits(&fixture).0,
        Some("claude-code".into()),
        Some(restore),
    );
    assert_eq!(restored.id, restored_again.id);
}

#[test]
fn a_tool_layer_is_found_by_any_spelling_of_its_name() {
    for spelling in [
        "claudecode",
        "claude-code",
        "claude_code",
        "Claude Code",
        "claude",
    ] {
        let layer = canonical_layer(PersonalRuleLayer::Tool {
            tool: spelling.into(),
        })
        .unwrap_or_else(|error| panic!("{spelling}: {error}"));
        assert_eq!(
            layer,
            PersonalRuleLayer::Tool {
                tool: CLAUDE_RULES.into()
            },
            "{spelling}"
        );
    }
    assert!(canonical_layer(PersonalRuleLayer::Tool {
        tool: "not-a-tool".into()
    })
    .is_err());
}

/// UX-SKILL-28: a line in a file a tool imports is credited to the tool that
/// owns the file, or to the file by name. A name the saved record cannot hold
/// leaves the line unknown, and the setup still opens.
#[test]
fn ux_skill_28_an_imported_file_is_named_not_the_tool_that_imports_it() {
    let fixture = Fixture::with_tool_files(&[
        (
            CLAUDE,
            "@~/.codex/AGENTS.md\n@~/notes/My-Team.md\n@~/notes/\u{2699}\u{fe0f}odd.md\n- Claude line.\n",
        ),
        (CODEX, "- Codex line.\n"),
        ("notes/My-Team.md", "- Team line.\n"),
        ("notes/\u{2699}\u{fe0f}odd.md", "- Odd line.\n"),
    ]);
    fixture.adopt_from_plan();
    let manifest = fixture.setup.load().unwrap().unwrap();
    let who = |line: &str| {
        let layers = std::iter::once(PersonalRuleLayer::Shared).chain(
            manifest
                .master
                .overlays
                .keys()
                .map(|tool| PersonalRuleLayer::Tool { tool: tool.clone() }),
        );
        layers
            .into_iter()
            .find_map(|layer| set_by(&manifest, &layer, line))
    };
    assert_eq!(who("- Codex line."), Some("Codex rules file".into()));
    assert_eq!(who("- Team line."), Some("My-Team.md rules file".into()));
    assert_eq!(who("- Claude line."), Some("Claude Code rules file".into()));
    assert_eq!(who("- Odd line."), None);
}

#[test]
fn ux_skill_56_bring_in_later_undo_restores_cursor_only_rule() {
    let fixture = adopted_fixture();
    fixture.sync_generated(&[]);
    std::fs::create_dir_all(fixture.setup.home.join(".cursor/rules")).unwrap();
    // One shared line changed since, so its own record must survive the move.
    fixture.write(
        CLAUDE,
        &format!("{}Said in Claude.\n", fixture.text(CLAUDE)),
    );
    fixture.sync_generated(&[]);
    let before = fixture.setup.load().unwrap().unwrap();
    let known = shared_set_by(&before);
    assert!(
        !known.is_empty() && known.iter().all(|(_, who)| who.is_some()),
        "{known:?}"
    );
    // Claude Code only imports the shared file, and Codex has the same lines:
    // the files that hold them are named, not the tool that imports them.
    let both = Some("AGENTS.md, Codex rules file".to_owned());
    assert!(known.iter().any(|(_, who)| *who == both), "{known:?}");
    fixture.write(".cursor/rules/wenlan.mdc", "Portable later rule.\n");
    let preview = fixture
        .setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    let result = fixture
        .setup
        .adopt_using(
            &preview.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    let id = result.bring_in_undo_id.expect("undo available");
    let after = shared_set_by(&fixture.setup.load().unwrap().unwrap());
    for line in &known {
        assert!(after.contains(line), "{line:?} lost its record: {after:?}");
    }
    assert!(after.contains(&(
        "Portable later rule.".into(),
        Some("Cursor rules file".into())
    )));
    perform_bring_in_undo(
        &fixture.setup,
        &id,
        &crate::skill_grow::ToolFileLines::nothing_generated(),
        &fixture_rule_renderer,
    )
    .unwrap();
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(!manifest.master.shared.contains("Portable later rule."));
    assert!(manifest.master.overlays["cursor"].contains("Portable later rule."));
}

#[test]
fn ux_skill_56_bring_in_preserves_rules_when_shared_source_changes() {
    let fixture = adopted_fixture();
    let mut current = fixture.setup.load().unwrap().unwrap().master;
    current.shared = "Existing rule.\n".into();
    let mut added = current.clone();
    added.shared = "Imported source.\nExisting rule.\nMoved portable rule.\n".into();
    extend_personal_master(&mut current, added);
    assert!(current.shared.contains("Imported source."));
    assert!(current.shared.contains("Existing rule."));
    assert!(current.shared.contains("Moved portable rule."));
}

#[test]
fn ux_skill_56_bring_in_keeps_local_bullet_duplicates_and_undo_available() {
    let fixture = Fixture::new();
    fixture.write(SHARED_RULES, "- Use Claude Code's plan mode.\n");
    fixture.write(
        CLAUDE,
        "@~/.agents/AGENTS.md\n* Use Claude Code's plan mode.\nPortable personal rule.\n",
    );
    let preview = fixture
        .setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    let result = fixture
        .setup
        .adopt_using(
            &preview.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    let id = result.bring_in_undo_id.expect("undo available");
    fixture.sync_generated(&[]);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert!(manifest.master.overlays[CLAUDE_RULES].contains("* Use Claude Code's plan mode."));
    assert_eq!(
        fixture.setup.status().unwrap().bring_in_undo_id.as_deref(),
        Some(id.as_str())
    );
}

#[test]
fn ux_skill_56_bring_in_keeps_two_protected_identical_occurrences() {
    let fixture = Fixture::new();
    fixture.write(SHARED_RULES, "- Use Claude Code's plan mode.\n");
    fixture.write(
        CLAUDE,
        "@~/.agents/AGENTS.md\n* Use Claude Code's plan mode.\n* Use Claude Code's plan mode.\n",
    );
    let preview = fixture
        .setup
        .preview_adoption_using(fixture_rule_renderer, fixture_skill_renderer)
        .unwrap();
    fixture
        .setup
        .adopt_using(
            &preview.token,
            fixture_rule_renderer,
            fixture_skill_renderer,
        )
        .unwrap();
    fixture.sync_generated(&[]);
    let manifest = fixture.setup.load().unwrap().unwrap();
    assert_eq!(
        manifest.master.overlays[CLAUDE_RULES]
            .matches("* Use Claude Code's plan mode.")
            .count(),
        2
    );
}

#[test]
fn ux_skill_56_overlapping_import_sources_keep_canonical_unique_rules_once() {
    let fixture = Fixture::new();
    fixture.write(SHARED_RULES, "Shared line.\nCanonical unique line.\n");
    fixture.write(".agents/other.md", "Shared line.\nOther unique line.\n");
    fixture.write(CLAUDE, "@~/.agents/AGENTS.md\n@~/.agents/other.md\n");
    let mut adoption = fixture.setup.discover_for_adoption(None).unwrap();
    assert!(adoption
        .imported_rule_paths
        .contains(std::path::Path::new(SHARED_RULES)));
    assert!(adoption
        .imported_rule_paths
        .contains(std::path::Path::new(".agents/other.md")));
    // Exercise the case where discovery selected the other imported source.
    adoption.shared = "Shared line.\nOther unique line.\n".into();
    apply_brought_in_rule_defaults(&mut adoption, None, &fixture.setup.home).unwrap();
    assert_eq!(
        adoption.shared.matches("Shared line.").count(),
        1,
        "{:?}",
        adoption.shared
    );
    assert_eq!(
        adoption.shared.matches("Canonical unique line.").count(),
        1,
        "{:?}",
        adoption.shared
    );
    assert_eq!(
        adoption.shared.matches("Other unique line.").count(),
        1,
        "{:?}",
        adoption.shared
    );
}

#[test]
fn ux_skill_56_unrelated_pointer_does_not_hide_canonical_import_lines() {
    let fixture = Fixture::new();
    fixture.write(SHARED_RULES, "Shared line.\nCanonical unique line.\n");
    fixture.write(".agents/other.md", "Shared line.\nOther unique line.\n");
    fixture.write(CLAUDE, "@~/.agents/AGENTS.md\n@~/.agents/other.md\n");
    let mut adoption = fixture.setup.discover_for_adoption(None).unwrap();
    adoption.shared = "Shared line.\nOther unique line.\n".into();
    adoption.read_when_needed.insert(
        "unrelated".into(),
        wenlan_core::rulesync_personal::ReadWhenNeeded {
            when: "Open the unrelated page".into(),
            body: "Unrelated body.\n".into(),
            only: BTreeSet::new(),
        },
    );
    apply_brought_in_rule_defaults(&mut adoption, None, &fixture.setup.home).unwrap();
    assert!(
        adoption.shared.contains("Canonical unique line."),
        "{:?}",
        adoption.shared
    );
}

#[test]
fn ux_skill_56_overlapping_structured_imports_are_refused_without_changing_files() {
    let fixture = Fixture::new();
    let canonical = "# Shared\nShared line.\nCanonical unique line.\n";
    let other = "# Shared\nShared line.\nOther unique line.\n";
    fixture.write(SHARED_RULES, canonical);
    fixture.write(".agents/other.md", other);
    fixture.write(CLAUDE, "@~/.agents/AGENTS.md\n@~/.agents/other.md\n");
    let mut adoption = fixture.setup.discover_for_adoption(None).unwrap();
    adoption.shared = other.into();
    let error =
        apply_brought_in_rule_defaults(&mut adoption, None, &fixture.setup.home).unwrap_err();
    assert!(error.to_string().contains("Reconcile"), "{error}");
    assert_eq!(fixture.text(SHARED_RULES), canonical);
    assert_eq!(fixture.text(".agents/other.md"), other);
}

#[test]
fn ux_skill_56_bring_in_keeps_matching_text_inside_a_code_fence() {
    let fixture = Fixture::new();
    fixture.write(SHARED_RULES, "echo hello\n");
    let mut adoption = fixture.setup.discover_for_adoption(None).unwrap();
    adoption
        .overlays
        .insert("codexcli".into(), "```sh\necho hello\n```\n".into());
    apply_brought_in_rule_defaults(&mut adoption, None, &fixture.setup.home).unwrap();
    assert!(adoption.overlays["codexcli"].contains("```sh\necho hello\n```"));
}

#[test]
fn ux_skill_56_bring_in_preserves_canonical_line_order_and_repeats() {
    let fixture = Fixture::new();
    fixture.write(SHARED_RULES, "First.\nFirst.\nSecond.\n");
    let mut adoption = fixture.setup.discover_for_adoption(None).unwrap();
    adoption.shared = "Second.\nFirst.\n".into();
    apply_brought_in_rule_defaults(&mut adoption, None, &fixture.setup.home).unwrap();
    assert!(
        adoption.shared.starts_with("First.\nFirst.\nSecond.\n"),
        "{}",
        adoption.shared
    );
}

/// UX-SKILL-38: after the move, a rulesync home file that still holds
/// Wenlan's old part for one project loses it at the next sync, and the
/// person's own text stays.
#[test]
fn ux_skill_38_rulesync_home_file_drops_the_old_project_part() {
    use super::super::tests::CODEX;
    const PROJECT_RULE: &str = "Run the release checklist before tagging a version.";
    let fixture = adopted_fixture();
    let old_part = format!(
        "## Rules for one project\n\nKept by Wenlan from my own pages. Wenlan rewrites this \
         part; change the pages, not these lines. Follow at most one group below: the one of \
         the project your working folder is in.\n\nProject Origin:\n- {PROJECT_RULE}\n"
    );
    let copied = format!("Keep this.\n\n{old_part}\n## Notes\nKeep this too.\n");
    let fresh = Fixture::with_tool_files(&[(CODEX, &copied)]);
    fresh.adopt_from_plan();
    let master = fresh.setup.load().unwrap().unwrap().master;
    let own = master.authored_rule_text("codexcli");
    assert!(
        own.contains("Keep this.") && own.contains("Keep this too.") && !own.contains(PROJECT_RULE),
        "{own}"
    );

    // The old part reached the file as a generated section after the
    // person's text, as Wenlan wrote it before.
    fixture.sync_generated(&[wenlan_core::skill_grow::team_part_entry(&old_part)]);
    let path = fixture.setup.home.join(CODEX);
    let before = std::fs::read_to_string(&path).unwrap();
    assert!(before.contains(PROJECT_RULE), "{before}");
    let report = fixture.sync_generated(&[]);
    assert!(report.blocked.is_empty(), "{report:?}");
    let after = std::fs::read_to_string(&path).unwrap();
    assert!(!after.contains(PROJECT_RULE), "{after}");
    assert!(!after.contains("## Rules for one project"), "{after}");
    let own = before
        .split("## Rules for one project")
        .next()
        .unwrap()
        .trim_end();
    assert!(after.starts_with(own), "{after}");
}

#[test]
fn ux_skill_36_removed_tool_keeps_waiting_plan_after_two_yes_answers() {
    use super::super::tests::{CLAUDE, CODEX};
    let f = adopted_fixture();
    let plan = add_shared_line(&f, "Shared for every tool.");
    let before = f.setup.load().unwrap().unwrap().master;
    let claude = f.text(CLAUDE);
    std::fs::remove_dir_all(f.setup.home.join(CODEX).parent().unwrap()).unwrap();
    for _ in 0..2 {
        assert_eq!(
            apply(&f, &plan).unwrap_err().to_string(),
            refusal::WAITING_PLAN_OUT_OF_DATE
        );
        assert_eq!(find_plan(&f.setup, &plan.id, false).unwrap().response, plan);
        let after = f.setup.load().unwrap().unwrap().master;
        assert_eq!(after.shared, before.shared);
        assert_eq!(after.overlays, before.overlays);
        assert_eq!(f.text(CLAUDE), claude);
    }
    decline_and_settle(&f.setup, &plan.id).unwrap();
    assert!(find_plan(&f.setup, &plan.id, false).is_err());
}
