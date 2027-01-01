// SPDX-License-Identifier: Apache-2.0
//! Rule-file review questions answered in the host's own question box.

use axum::http::HeaderMap;
use wenlan_types::personal_rules::{review_question_lines, AiToolAnswerSource};
use wenlan_types::rulesync::{
    AiToolRuleReview, AiToolRuleReviewAnswer, AiToolRuleReviews, RulesReviewContent,
    RulesReviewItem,
};

use super::personal_rules::ai_tool::{
    peer_address, require_ai_tool, Peer, ANSWER_IN_WENLAN, MOST_ASKED_TEXT, SHOWN_LAYER_WORDS,
    SHOWN_LINE_WORDS,
};
use super::*;

/// `?tool_edits_only=true` leaves out proposed rule changes: a `wenlan-mcp`
/// that already asked about them from their own list would count them twice.
#[derive(Debug, Default, serde::Deserialize)]
pub(super) struct WaitingQuery {
    #[serde(default)]
    tool_edits_only: bool,
}

pub(super) async fn waiting(
    peer: Peer,
    headers: HeaderMap,
    axum::extract::Query(query): axum::extract::Query<WaitingQuery>,
) -> Result<Json<AiToolRuleReviews>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    // With rule sync off nothing waits for a review: say so, not a refusal.
    if !wenlan_core::rulesync_personal::enabled() {
        return Ok(Json(AiToolRuleReviews::default()));
    }
    crate::rulesync_registry::require_personal_scope(&headers)?;
    tokio::task::spawn_blocking(move || reviews(&Setup::system()?, query.tool_edits_only))
        .await
        .map_err(|error| ServerError::Internal(error.to_string()))?
        .map(Json)
        .map_err(personal_rules::server_error)
}

pub(super) async fn answer(
    State(state): State<SharedState>,
    peer: Peer,
    headers: HeaderMap,
    Json(request): Json<AiToolRuleReviewAnswer>,
) -> Result<Json<RulesSyncReport>, ServerError> {
    require_ai_tool(
        &headers,
        peer_address(peer),
        crate::security::bind_scope_from_env(),
    )?;
    crate::rulesync_registry::require_personal_scope(&headers)?;
    if request.source != AiToolAnswerSource::HostPrompt {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    }
    let generated = if state.read().await.db.is_some() {
        personal_rules::tool_lines_within(&state, personal_rules::LIBRARY_WAIT).await?
    } else {
        crate::skill_grow::ToolFileLines::nothing_generated()
    };
    let (report, (before, after)) = tokio::task::spawn_blocking(move || {
        let setup = Setup::system_ready().map_err(personal_rules::server_error)?;
        Ok::<_, ServerError>(personal_rules::around_shared(&setup, || {
            answer_shown(&setup, &request, |root, manifest| {
                setup.sync_member(root, manifest, &generated, SyncCaller::Background)
            })
        }))
    })
    .await
    .map_err(|error| ServerError::Internal(error.to_string()))??;
    let mut report = report?;
    // A yes in an AI tool changes no team copy: say which copies were left
    // as they were (UX-RULE-SHARE-1).
    let settings = wenlan_core::shared_space::settings_path();
    report.team = personal_rules::follow_to_team(&state, settings, before, after, false).await;
    Ok(Json(report))
}

fn answer_shown(
    setup: &Setup,
    request: &AiToolRuleReviewAnswer,
    sync: impl FnOnce(&FileRoot, &mut Manifest) -> Result<RulesSyncReport>,
) -> Result<RulesSyncReport, ServerError> {
    if request.source != AiToolAnswerSource::HostPrompt {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    }
    let waiting = waiting_reviews(setup).map_err(personal_rules::server_error)?;
    let card = waiting
        .cards
        .into_iter()
        .find(|card| card.id == request.id)
        .ok_or_else(|| ServerError::ValidationError(ANSWER_IN_WENLAN.into()))?;
    if card.token != request.token {
        return Err(ServerError::Conflict(
            personal_rules::ai_tool::NOT_SHOWN.into(),
        ));
    }
    if !card.answers.contains(&request.choice) {
        return Err(ServerError::ValidationError(ANSWER_IN_WENLAN.into()));
    }
    let decision = PullbackDecision {
        id: card.id.clone(),
        action: request.choice,
        file: None,
    };
    setup
        .review_as(
            &decision,
            personal_rules::MasterChangeOrigin::AiTool,
            Some((&card, &request.token)),
            sync,
        )
        .map_err(personal_rules::server_error)
}

/// Include every managed rule file: a change to another tool can change what
/// answering the card would do, even if the edited file itself is unchanged.
pub(super) fn token(
    root: &FileRoot,
    manifest: &Manifest,
    card: &AiToolRuleReview,
) -> Result<String> {
    let files = manifest
        .delivered
        .iter()
        .filter_map(|(path, delivery)| matches!(delivery.kind, Kind::Rule { .. }).then_some(path))
        // A file that can't be read counts by its error, so one unreadable
        // file of another tool never hides every card.
        .map(|path| {
            (
                path,
                root.read(path, false).map_err(|error| error.to_string()),
            )
        })
        .collect::<Vec<_>>();
    fingerprint(&(
        manifest,
        &card.id,
        &card.reason,
        &card.tool,
        &card.before,
        &card.after,
        &card.answers,
        card.leaves_shared,
        card.tool_only_moves,
        card.only_changed_lines,
        files,
    ))
}

fn rule_items(setup: &Setup) -> Result<Vec<RulesReviewItem>> {
    Ok(review_list::local_queue(setup)?.items.into_iter().filter(|item| {
        matches!(&item.content, RulesReviewContent::PersonalPlan { .. }) ||
        matches!(&item.content, RulesReviewContent::ToolEdit { card } if
            matches!(card.reason_code, Some(Code::ScopeEdit | Code::UnverifiedRule | Code::CompetingRules | Code::RuleFileRemoved | Code::ReadWhenNeededEdit)))
    }).collect())
}

/// Several tools got the very same edit, so one answer covers them.
fn same_edit(card: &PullbackCard) -> bool {
    card.files.len() > 1
        && matches!(
            card.reason_code,
            Some(Code::ScopeEdit | Code::UnverifiedRule)
        )
}

fn tool_names(card: &PullbackCard) -> String {
    let names: Vec<&str> = card
        .files
        .iter()
        .filter_map(|file| tool_for_path(Path::new(file)))
        .map(|target| target.tool.display_name())
        .collect();
    super::share::tool_list(&names)
}

fn reason(item: &RulesReviewItem) -> String {
    let RulesReviewContent::ToolEdit { card } = &item.content else {
        return "A proposed rule change needs your review.".into();
    };
    if same_edit(card) {
        return format!(
            "The same change was made in the rules files of {}.",
            tool_names(card)
        );
    }
    if card.files.len() != 1 {
        return "Several tools changed the same rule.".into();
    }
    if card.reason_code == Some(Code::ReadWhenNeededEdit) {
        return "A rule was changed in its file.".into();
    }
    let tool = tool_for_path(Path::new(&card.files[0]))
        .map(|target| target.tool.display_name())
        .unwrap_or("An AI tool");
    if card.reason_code == Some(Code::RuleFileRemoved) {
        format!("{tool}'s rules file was removed outside Wenlan.")
    } else {
        format!("{tool}'s rules file was changed outside Wenlan.")
    }
}

/// The lines a card's one-hunk diff takes out and puts in, each side
/// joined; `None` for several hunks (a move between them would read as no
/// change) or a line hidden as `[redacted]`.
fn diff_sides(diff: &str) -> Option<(String, String)> {
    let (mut before, mut after) = (String::new(), String::new());
    // The file names come before the first `@@`; after it a `---` line is
    // a removed line like any other.
    let mut hunks = 0;
    for line in diff.lines().skip_while(|line| !line.starts_with("@@")) {
        if line.starts_with("@@") {
            hunks += 1;
            continue;
        }
        let (side, text) = match line.split_at_checked(1) {
            Some(("-", text)) => (&mut before, text),
            Some(("+", text)) => (&mut after, text),
            _ => continue,
        };
        if text.starts_with("[redacted]") {
            return None;
        }
        side.push_str(text);
        side.push('\n');
    }
    (hunks == 1).then_some((before, after))
}

/// [`diff_sides`] for a question that can name no place: `None` when a line
/// taken out is in the rules twice, as it could be either one.
fn placeless_sides(diff: &str, rules: &str) -> Option<(String, String)> {
    let (before, after) = diff_sides(diff)?;
    // The one-line question leaves the bullet out.
    fn words(line: &str) -> &str {
        line.trim_start_matches(['-', '*', '+', ' ', '\t'])
            .trim_end()
    }
    let copies = |line: &str| {
        let same = |kept: &&str| words(kept) == words(line);
        rules.lines().filter(same).count()
    };
    let twice = |line: &str| !line.trim().is_empty() && copies(line) > 1;
    (!before.lines().any(twice)).then_some((before, after))
}

fn card_at(setup: &Setup, item: &RulesReviewItem) -> Result<Option<AiToolRuleReview>> {
    let RulesReviewContent::ToolEdit { card } = &item.content else {
        return Ok(None);
    };
    if card.files.len() != 1 && !same_edit(card)
        || matches!(
            card.reason_code,
            Some(Code::RuleFileRemoved | Code::ReadWhenNeededEdit)
        )
    {
        return Ok(None);
    }
    let path = Path::new(&card.files[0]);
    let Some(tool) = tool_for_path(path) else {
        return Ok(None);
    };
    let manifest = setup
        .load_if_present()?
        .context("run wenlan rules adopt first")?;
    let Some(delivery) = manifest.delivered.get(path) else {
        return Ok(None);
    };
    let Kind::Rule { base, .. } = &delivery.kind else {
        return Ok(None);
    };
    let mut only_changed_lines = false;
    let (before, after) = if let Some(scope) = scope_reviews_on_card(&manifest, &item.id)?.first() {
        if item.answers.contains(&PullbackAction::Revert)
            && rulesync_layers::only_personal(base)? != scope.before
        {
            // The shared rules moved on since the card was made: show the
            // card's own changed lines, which Use in all tools and Keep in
            // the tool apply.
            // Put back would then drop the tool's whole version, which
            // these lines do not show: that answer stays in Wenlan.
            only_changed_lines = true;
            let Some(sides) = placeless_sides(&card.diff, &scope.before) else {
                return Ok(None);
            };
            sides
        } else {
            (scope.before.clone(), scope.after.clone())
        }
    } else {
        let root = setup.home_files()?;
        let current = read_rule(&root, path, Some(&delivery.kind))?;
        (
            rulesync_layers::only_personal(text(
                delivery.observed.as_ref().unwrap_or(&delivery.delivered),
            )?)?,
            rulesync_layers::only_personal(text(&current)?)?,
        )
    };
    let Some(lines) = review_question_lines(&before, &after, !only_changed_lines) else {
        return Ok(None);
    };
    if SHOWN_LAYER_WORDS
        + lines
            .iter()
            .map(|line| SHOWN_LINE_WORDS + line.chars().count())
            .sum::<usize>()
        > MOST_ASKED_TEXT
    {
        return Ok(None);
    }
    let answers: Vec<PullbackAction> = item
        .answers
        .iter()
        .copied()
        .filter(|action| !(only_changed_lines && *action == PullbackAction::Revert))
        .collect();
    let tool_only_moves = answers.contains(&PullbackAction::ToolOnly)
        && setup
            .preview_review(&PullbackDecision {
                id: item.id.clone(),
                action: PullbackAction::ToolOnly,
                file: None,
            })
            .inspect_err(|error| tracing::debug!(%error, "No Keep-only preview for the box"))
            .is_ok_and(|preview| {
                preview
                    .plan_codes
                    .iter()
                    .any(|notice| notice.code == Code::ToolOnlyMovesLines)
            });
    Ok(Some(AiToolRuleReview {
        id: item.id.clone(),
        token: String::new(),
        reason: reason(item),
        tool: if same_edit(card) {
            tool_names(card)
        } else {
            tool.tool.display_name().into()
        },
        before,
        after,
        answers,
        leaves_shared: card.leaves_shared.contains(&card.files[0]),
        tool_only_moves,
        only_changed_lines,
    }))
}

fn snapshot(setup: &Setup, items: &[RulesReviewItem]) -> Result<Vec<AiToolRuleReview>> {
    let mut cards = Vec::new();
    if items.is_empty() {
        return Ok(cards);
    }
    let _lock = setup.lock_quick()?;
    let root = setup.home_files()?;
    let Some(manifest) = setup.load()? else {
        return Ok(cards);
    };
    for item in items {
        let Some(mut card) = card_at(setup, item)? else {
            continue;
        };
        card.token = token(&root, &manifest, &card)?;
        cards.push(card);
    }
    Ok(cards)
}

pub(super) fn waiting_reviews(setup: &Setup) -> Result<AiToolRuleReviews> {
    reviews(setup, false)
}

fn reviews(setup: &Setup, tool_edits_only: bool) -> Result<AiToolRuleReviews> {
    let rule_items = |setup| -> Result<Vec<RulesReviewItem>> {
        let mut items = rule_items(setup)?;
        items.retain(|item| {
            !tool_edits_only || !matches!(item.content, RulesReviewContent::PersonalPlan { .. })
        });
        Ok(items)
    };
    // Status itself takes the setup lock. Two matching reads bind its card
    // and choices to the same locked state used to compute their tokens.
    let items = rule_items(setup)?;
    let cards = snapshot(setup, &items)?;
    let again = rule_items(setup)?;
    ensure!(
        items == again && cards == snapshot(setup, &again)?,
        "Rule review changed. Ask again."
    );
    let first_askable = items
        .first()
        .is_some_and(|item| cards.first().is_some_and(|card| card.id == item.id));
    Ok(AiToolRuleReviews {
        count: items.len(),
        first_reason: items.first().map(reason),
        first_askable,
        cards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rulesync_routes::tests::{Fixture, CLAUDE, CODEX};

    fn waiting_scope() -> Fixture {
        let fixture = Fixture::new();
        fixture.adopt_from_plan();
        fixture.write(CODEX, &fixture.text(CODEX).replace("Second rule.\n", ""));
        let pending = fixture.sync_with("");
        assert_eq!(pending.proposals.len(), 1);
        fixture
    }

    /// A proposed change has its own list, so it is not counted here again
    /// and never hides a tool edit the box can ask about.
    #[test]
    fn ux_chat_23_a_proposed_change_is_not_counted_as_a_review_too() {
        let fixture = waiting_scope();
        let shared = fixture.setup.load().unwrap().unwrap().master.shared;
        let edit = wenlan_types::personal_rules::PersonalRuleEdit {
            layer: wenlan_types::personal_rules::PersonalRuleLayer::Shared,
            text: format!("# New heading\n- Rule.\n\n{shared}"),
            remove: false,
        };
        personal_rules::tests::propose_with_origin(
            &fixture,
            vec![edit],
            Some("codex".into()),
            None,
        );
        assert_eq!(waiting_reviews(&fixture.setup).unwrap().count, 2);
        let edits = reviews(&fixture.setup, true).unwrap();
        assert_eq!((edits.count, edits.first_askable), (1, true));
    }

    #[test]
    fn ux_chat_21_ai_tool_lists_and_applies_a_scope_review() {
        let fixture = waiting_scope();
        let waiting = waiting_reviews(&fixture.setup).unwrap();
        assert_eq!(waiting.count, 1);
        let card = &waiting.cards[0];
        assert_eq!(card.tool, "Codex");
        assert!(card.before.contains("Second rule."));
        assert!(!card.after.contains("Second rule."));
        assert_eq!(card.answers, rule_items(&fixture.setup).unwrap()[0].answers);
        let request = AiToolRuleReviewAnswer {
            id: card.id.clone(),
            token: card.token.clone(),
            choice: PullbackAction::AllTools,
            source: AiToolAnswerSource::HostPrompt,
        };
        let result = answer_shown(&fixture.setup, &request, |root, manifest| {
            fixture.sync_review(root, manifest)
        })
        .unwrap();
        assert!(result.proposals.is_empty(), "{result:?}");
        assert!(!fixture.text(CLAUDE).contains("Second rule."));
        let manifest = fixture.setup.load().unwrap().unwrap();
        assert!(manifest
            .personal_rule_history
            .iter()
            .any(
                |id| personal_rules::read_version(&fixture.setup, &manifest, id)
                    .unwrap()
                    .summary
                    .answered_via
                    == Some(wenlan_types::personal_rules::AnsweredVia::AiTool)
            ));

        let fixture = waiting_scope();
        let card = waiting_reviews(&fixture.setup).unwrap().cards.remove(0);
        let history = fixture.setup.load().unwrap().unwrap().personal_rule_history;
        let request = AiToolRuleReviewAnswer {
            id: card.id,
            token: card.token,
            choice: PullbackAction::Revert,
            source: AiToolAnswerSource::HostPrompt,
        };
        answer_shown(&fixture.setup, &request, |root, manifest| {
            fixture.sync_review(root, manifest)
        })
        .unwrap();
        assert_eq!(
            fixture.setup.load().unwrap().unwrap().personal_rule_history,
            history
        );
    }

    /// The usual hand edit, a new group with its own heading, is asked too:
    /// the box shows its lines even where no kept line names the spot.
    #[test]
    fn ux_chat_21_a_new_group_added_by_hand_is_asked() {
        let fixture = Fixture::new();
        fixture.adopt_from_plan();
        fixture.write(
            CLAUDE,
            &format!(
                "{}\n## Guard\n- Never push to main.\n",
                fixture.text(CLAUDE)
            ),
        );
        fixture.sync_with("");
        let waiting = waiting_reviews(&fixture.setup).unwrap();
        assert!(waiting.first_askable, "{waiting:?}");
        let lines =
            review_question_lines(&waiting.cards[0].before, &waiting.cards[0].after, true).unwrap();
        assert!(
            lines
                .iter()
                .any(|line| line.ends_with("- Never push to main.")),
            "{lines:?}"
        );
    }

    /// When the shared rules moved on since a card was made, the box shows
    /// the card's own lines (a removed `---` line is a line) and names no
    /// spot.
    #[test]
    fn ux_chat_21_a_card_older_than_the_shared_rules_shows_its_own_lines() {
        let (before, after) = diff_sides(
            "--- .claude/CLAUDE.md\n+++ .claude/CLAUDE.md\n@@ -5,2 +5,1 @@\n-- Say which file.\n--- \n+- Always say which file.\n",
        )
        .unwrap();
        // Two hunks, or a hidden key line, are answered in Wenlan.
        assert!(diff_sides("@@ -1 +1 @@\n-a\n+b\n@@ -9 +9 @@\n-c\n+d\n").is_none());
        assert!(diff_sides("@@ -1 +1 @@\n-[redacted]\n+b\n").is_none());
        assert_eq!(before, "- Say which file.\n-- \n");
        assert_eq!(after, "- Always say which file.\n");
        // A dash line could read as an underline: not asked in the box.
        assert!(review_question_lines(&before, &after, false).is_none());
        let lines = review_question_lines("- Say which file.\n", &after, false).unwrap();
        assert_eq!(
            lines,
            [
                "  remove: - Say which file.",
                "  add: - Always say which file."
            ]
        );
        // The rules hold the line twice: nothing says which one it was.
        let diff = "@@ -5 +5 @@\n-- Use tabs.\n+- Use spaces.\n";
        let once = "# Code\n\n- Use tabs.\n\n# Docs\n\n- Be brief.\n";
        assert!(placeless_sides(diff, once).is_some());
        for other in ["- Use tabs.", "  * Use tabs."] {
            let twice = once.replace("- Be brief.", other);
            assert!(placeless_sides(diff, &twice).is_none(), "{other}");
        }
    }

    #[test]
    fn ux_chat_21_ai_tool_refuses_stale_or_non_box_answers() {
        let fixture = waiting_scope();
        let card = waiting_reviews(&fixture.setup).unwrap().cards.remove(0);
        let mut request = AiToolRuleReviewAnswer {
            id: card.id.clone(),
            token: "stale".into(),
            choice: PullbackAction::AllTools,
            source: AiToolAnswerSource::HostPrompt,
        };
        assert!(
            answer_shown(&fixture.setup, &request, |root, manifest| fixture
                .sync_review(root, manifest))
            .is_err()
        );
        request.token = card.token;
        request.source = AiToolAnswerSource::CardButton;
        assert!(
            answer_shown(&fixture.setup, &request, |root, manifest| fixture
                .sync_review(root, manifest))
            .is_err()
        );
        request.source = AiToolAnswerSource::HostPrompt;
        request.choice = PullbackAction::Dismiss;
        assert!(
            answer_shown(&fixture.setup, &request, |root, manifest| fixture
                .sync_review(root, manifest))
            .is_err()
        );
        assert_eq!(waiting_reviews(&fixture.setup).unwrap().count, 1);
        assert!(fixture.text(CLAUDE).contains("Second rule."));
        fixture.write(
            CLAUDE,
            &fixture.text(CLAUDE).replace("One rule.", "Edited later."),
        );
        request.choice = PullbackAction::AllTools;
        assert!(
            answer_shown(&fixture.setup, &request, |root, manifest| fixture
                .sync_review(root, manifest))
            .is_err()
        );

        // An unchanged line used to locate a change can contain a path too.
        for private in [
            "/private/example",
            "$home",
            "$env:USERPROFILE",
            "C:\\private",
        ] {
            let fixture = Fixture::new();
            for path in [".agents/AGENTS.md", CODEX] {
                fixture.write(
                    path,
                    &fixture
                        .text(path)
                        .replace("One rule.", &format!("One rule: {private}.")),
                );
            }
            fixture.adopt_from_plan();
            fixture.write(CODEX, &fixture.text(CODEX).replace("Second rule.\n", ""));
            fixture.sync_with("");
            // The box then shows only the changed line, never the path.
            let waiting = waiting_reviews(&fixture.setup).unwrap();
            assert_eq!(waiting.count, 1);
            let card = &waiting.cards[0];
            let lines = review_question_lines(&card.before, &card.after, true).unwrap();
            assert!(
                lines.iter().all(|line| !line.contains(private)),
                "{lines:?}"
            );
            assert!(
                lines.iter().any(|line| line.contains("Second rule.")),
                "{lines:?}"
            );
        }
    }
}
