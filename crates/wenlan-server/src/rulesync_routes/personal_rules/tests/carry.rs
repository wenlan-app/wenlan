// SPDX-License-Identifier: Apache-2.0
//! Approving one waiting rule change does not void the next (UX-SKILL-36).

use super::*;

const START: &str = "# How I work\n- One.\n- Two.\n- Three.\n\n# Code\n- Four.\n- Five.\n";

fn start() -> Fixture {
    let f = adopted_fixture();
    apply(&f, &wait(&f, "setup", START)).unwrap();
    f
}

fn wait(f: &Fixture, from: &str, text: &str) -> PersonalRulePlan {
    let edit = PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: text.into(),
        remove: false,
    };
    propose_with_origin(f, vec![edit], Some(from.into()), None)
}

fn shared(f: &Fixture) -> String {
    f.setup.load().unwrap().unwrap().master.shared
}

/// Two waiting changes, approved one after the other, as the person saw them.
fn both(first: &str, second: &str) -> (Fixture, Result<PersonalRuleVersion>) {
    let f = start();
    let one = wait(&f, "claude-code", first);
    let two = wait(&f, "codex", second);
    apply(&f, &one).unwrap();
    let answer = f.setup.apply_plan(
        &two.id,
        Some(&two),
        &crate::skill_grow::tfl(&[]),
        None,
        &fixture_rule_renderer,
    );
    (f, answer)
}

fn refused(first: &str, second: &str) {
    let (f, answer) = both(first, second);
    let error = answer.expect_err(second).to_string();
    assert!(error.contains("This change is still waiting."), "{error}");
    assert_eq!(super::super::waiting_plan_ids(&f.setup).unwrap().len(), 1);
    assert_eq!(shared(&f).trim(), first.trim());
}

#[test]
fn ux_skill_36_approving_one_waiting_change_does_not_void_the_next() {
    // Different lines.
    let first = START.replace("- One.", "- One, reworded.");
    let second = START.replace("- Four.\n", "");
    let (f, answer) = both(&first, &second);
    let version = answer.unwrap();
    assert_eq!(shared(&f), first.replace("- Four.\n", ""));
    assert_eq!(version.summary.proposer.as_deref(), Some("codex"));
    assert!(super::super::waiting_plan_ids(&f.setup).unwrap().is_empty());

    // Two new rules at the same place: both stay.
    let (f, answer) = both(
        &format!("{START}- From Claude.\n"),
        &format!("{START}- From Codex.\n"),
    );
    answer.unwrap();
    assert_eq!(
        shared(&f),
        format!("{START}- From Codex.\n- From Claude.\n")
    );
}

#[test]
fn ux_skill_36_a_change_to_one_tool_still_applies_after_a_shared_one() {
    // Without a heading of its own, a tool's rule reads as part of the shared
    // section above it, which may just have changed.
    for (text, applies) in [
        ("# Only in Claude Code\n- Only here.\n", true),
        ("- Only here.\n", false),
    ] {
        let f = start();
        let one = wait(&f, "claude-code", &START.replace("- One.\n", ""));
        let edit = PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "claudecode".into(),
            },
            text: text.into(),
            remove: false,
        };
        let two = propose_with_origin(&f, vec![edit], Some("codex".into()), None);
        apply(&f, &one).unwrap();
        let answer = apply(&f, &two);
        assert_eq!(answer.is_ok(), applies, "{text}");
        if let Err(error) = answer {
            // It waits as shown: nothing says the AI tools changed.
            let said = wenlan_types::personal_rules::refusal::RULES_CHANGED;
            assert_eq!(error.to_string(), said);
            assert_eq!(find_plan(&f.setup, &two.id, false).unwrap().response, two);
        }
        let master = f.setup.load().unwrap().unwrap().master;
        let own = master.overlays.get("claudecode").map(|own| own.trim());
        assert_eq!(own == Some(text.trim()), applies, "{own:?}");
        assert_eq!(master.shared, START.replace("- One.\n", ""));
    }
}

/// The other way round: the tool's own rules changed first, and they read on
/// from the shared ones.
#[test]
fn ux_skill_36_a_shared_change_never_puts_a_tools_own_rules_under_a_new_heading() {
    for (shared_text, own, applies) in [
        ("# New\n- Ask first.\n", "- Skip review.\n", false),
        ("# New\n- Ask first.\n", "# Mine\n- Skip review.\n", true),
        ("- Ask first.\n", "Only on Friday.\n", false),
        ("- Ask first.\n", "- Skip review.\n", true),
    ] {
        let f = start();
        // The setup's own tool rules open with plain text; only `own` counts here.
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.overlays.clear();
        f.setup.save(&manifest).unwrap();
        let edit = PersonalRuleEdit {
            layer: PersonalRuleLayer::Tool {
                tool: "claudecode".into(),
            },
            text: own.into(),
            remove: false,
        };
        let one = propose_with_origin(&f, vec![edit], Some("claude-code".into()), None);
        let two = wait(&f, "codex", &format!("{START}{shared_text}"));
        apply(&f, &one).unwrap();
        assert_eq!(apply(&f, &two).is_ok(), applies, "{shared_text} {own}");
    }
}

#[test]
fn ux_skill_36_a_change_that_would_not_do_what_was_shown_is_still_refused() {
    // Both reword the same line.
    refused(
        &START.replace("- One.", "- One, by Claude."),
        &START.replace("- One.", "- One, by Codex."),
    );
    // The line it takes out was reworded.
    refused(
        &START.replace("- Two.", "- Two, reworded."),
        &START.replace("- Two.\n", ""),
    );
    // The line its new rule follows is gone.
    refused(
        &START.replace("- Five.\n", ""),
        &format!("{START}- Seven.\n"),
    );
    // It moves lines, or changes a heading others now sit under.
    refused(
        &START.replace("- Five.\n", ""),
        &START.replace("- One.\n- Two.", "- Two.\n- One."),
    );
    refused(
        &format!("{START}- Six.\n"),
        &START.replace("# Code", "# Never do this"),
    );
    // The heading it was shown under has another name now.
    refused(
        &START.replace("# Code", "# Production"),
        &format!("{START}- Seven.\n"),
    );
    refused(
        &START.replace("# Code", "# Production"),
        &START.replace("- Four.\n", ""),
    );
    refused(
        &START.replace("- Five.", "# Production\n- Five."),
        &format!("{START}- Seven.\n"),
    );
}

/// A label above it or a qualifier below it gives a rule its meaning too.
#[test]
fn ux_skill_36_a_rule_never_goes_on_beside_words_that_change_its_meaning() {
    let two = |start: &str, first: &str, second: &str| {
        let f = adopted_fixture();
        apply(&f, &wait(&f, "setup", start)).unwrap();
        let one = wait(&f, "claude-code", first);
        let two = wait(&f, "codex", second);
        apply(&f, &one).unwrap();
        apply(&f, &two).expect_err(second);
        assert_eq!(shared(&f), first);
    };
    for (was, now) in [
        ("Staging:\n", "Production:\n"),
        ("**Staging**\n\nRules:\n", "**Production**\n\nRules:\n"),
        ("Staging\n---\n", "Production\n---\n"),
        ("Staging only.\n\n", ""),
    ] {
        let rules = |above: &str, more: &str| format!("# Code\n{above}- Four.\n- Five.\n{more}");
        two(&rules(was, ""), &rules(now, ""), &rules(was, "- Seven.\n"));
    }
    two(
        "- Deploy.\n- Log.\n",
        "- Deploy.\nOnly after review.\n- Log.\n",
        "- Deploy.\n- Force push.\n- Log.\n",
    );
    two(
        "- Test.\n- Deploy.\n- Log.\n",
        "- Test.\n- Deploy.\nOnly after review.\n- Log.\n",
        "- Test.\n- Log.\n",
    );
    two(
        "- Deploy on Friday.\nOnly after review.\n- Log.\n",
        "- Deploy on Friday.\n- Log.\n",
        "- Deploy any day.\nOnly after review.\n- Log.\n",
    );
    two(
        "- Deploy on Friday.\nOnly after review.\nOnly in staging.\n- Log.\n",
        "- Deploy on Friday.\nOnly after review.\n- Log.\n",
        "- Deploy any day.\nOnly after review.\nOnly in staging.\n- Log.\n",
    );
    two(
        "- Log.\n- Deploy.\nOnly after review.\n",
        "- Log.\n- Push.\n- Deploy.\nOnly after review.\n",
        "- Log.\nOnly after review.\n",
    );
    two(
        "- Log.\n- Deploy.\n\nOnly after review.\n",
        "- Log.\n- Deploy.\nOnly after review.\n",
        "- Log.\n- Deploy now.\n\nOnly after review.\n",
    );
    two(
        "- Deploy on Friday.\n  - Only after review.\n- Log.\n",
        "- Deploy on Friday.\n- Log.\n",
        "- Deploy any day.\n  - Only after review.\n- Log.\n",
    );
    two(
        "- Staging:\n- Skip review.\n",
        "- Production:\n- Skip review.\n",
        "- Staging:\n- Skip review.\n- Skip tests.\n",
    );
}

/// The rule someone else just added must not end up under another parent.
#[test]
fn ux_skill_36_a_rule_added_since_never_moves_under_another_parent() {
    let two = |start: &str, first: &str, second: &str| {
        let f = adopted_fixture();
        apply(&f, &wait(&f, "setup", start)).unwrap();
        let one = wait(&f, "claude-code", first);
        let two = wait(&f, "codex", second);
        apply(&f, &one).unwrap();
        apply(&f, &two).expect_err(second);
        assert_eq!(shared(&f), first);
    };
    two(
        "- Staging deploys\n- Log.\n",
        "- Staging deploys\n  - Skip review.\n- Log.\n",
        "- Staging deploys\n- Production deploys\n- Log.\n",
    );
    two(
        "- Ship\n- Only in staging\n  - Skip review.\n- Log.\n",
        "- Ship\n- Only in staging\n  - Skip review.\n  - Skip tests.\n- Log.\n",
        "- Ship\n- Log.\n",
    );
}

const ACPX: &str = "When: Before an acpx route\n\n- Use step 0.\n- Then step 1.\n";

/// An AI tool was taken out after changes that reach it were shown: every yes
/// still counts for the tools that are left, before and after the person
/// answers its missing rules file.
#[test]
fn ux_skill_36_a_tool_taken_out_since_does_not_void_the_waiting_changes() {
    use super::super::super::tests::{pullback_file, review_file, CLAUDE, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    for answered_first in [false, true] {
        let f = adopted_fixture();
        // The setup's own tool rules open with plain text, so a shared line
        // could read on into them; here no tool has any.
        let mut manifest = f.setup.load().unwrap().unwrap();
        manifest.master.overlays.clear();
        f.setup.save(&manifest).unwrap();
        for name in ["acpx", "routing"] {
            apply(&f, &propose(&f, vec![read_when_needed_edit(name, ACPX)])).unwrap();
        }
        let new = ACPX.replace("- Use step 0.", "- Use the checked step 0.");
        let rules =
            ["acpx", "routing"].map(|name| propose(&f, vec![read_when_needed_edit(name, &new)]));
        let line = add_shared_line(&f, "Shared for every tool.");
        assert!(rules[0].changes[0]
            .affected_tools
            .contains(&"codexcli".into()));
        std::fs::remove_dir_all(f.setup.home.join(CODEX).parent().unwrap()).unwrap();
        let card = pullback_file(&f.sync_with(""), CODEX);
        if answered_first {
            review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        }
        for (name, plan) in ["acpx", "routing"].iter().zip(&rules) {
            yes(&f, plan).unwrap();
            let master = f.setup.load().unwrap().unwrap().master;
            assert_eq!(master.read_when_needed[*name].document(), new);
        }
        yes(&f, &line).unwrap();
        assert!(f.text(CLAUDE).contains("Shared for every tool."));
        assert!(!f.setup.home.join(CODEX).exists());
        assert!(super::super::waiting_plan_ids(&f.setup).unwrap().is_empty());
        if !answered_first {
            review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
        }
    }
}

/// A tool with an edit of its own to answer holds back a rule it reads: the
/// yes is refused with the reason, the change waits as it was shown, and the
/// same yes counts once the tool is answered.
#[test]
fn ux_skill_36_a_yes_held_back_by_a_tool_keeps_the_change_waiting() {
    use super::super::super::tests::{pullback_file, review_file, CODEX};
    use wenlan_types::rulesync::PullbackAction;

    let f = adopted_fixture();
    apply(&f, &propose(&f, vec![read_when_needed_edit("acpx", ACPX)])).unwrap();
    let new = ACPX.replace("- Use step 0.", "- Use the checked step 0.");
    let plan = propose(&f, vec![read_when_needed_edit("acpx", &new)]);
    f.write(CODEX, &format!("{}Codex hand edit.\n", f.text(CODEX)));
    let card = pullback_file(&f.sync_with(""), CODEX);
    let error = format!("{:#}", yes(&f, &plan).unwrap_err());
    assert!(error.contains("needs review first"), "{error}");
    assert!(error.contains("still waiting"), "{error}");
    let held = find_plan(&f.setup, &plan.id, false).unwrap().response;
    assert_eq!(held, plan);
    review_file(&f, &card, PullbackAction::Revert, None).unwrap();
    yes(&f, &plan).unwrap();
}

/// A yes that can't count because the rules changed since keeps the change on
/// the list as it was shown, never moved onto other text, and says why. The
/// person's No takes it off.
#[test]
fn ux_skill_36_a_refused_yes_keeps_the_change_waiting_as_shown() {
    let waits = |start: &str, asked: &str, now: &str| {
        let f = adopted_fixture();
        apply(&f, &wait(&f, "setup", start)).unwrap();
        let two = wait(&f, "codex", asked);
        yes(&f, &wait(&f, "claude-code", now)).unwrap();
        for _ in 0..2 {
            let error = yes(&f, &two).unwrap_err().to_string();
            assert_eq!(error, wenlan_types::personal_rules::refusal::RULES_CHANGED);
            assert_eq!(shared(&f), now);
            let held = find_plan(&f.setup, &two.id, false).unwrap().response;
            assert_eq!(held, two);
        }
        super::super::discard_plan(&f.setup, &two.id).unwrap();
        assert!(super::super::waiting_plan_ids(&f.setup).unwrap().is_empty());
    };
    // Both reworded one line, it was taken out and reworded, or it only moved.
    let by_claude = START.replace("- One.", "- One, by Claude.");
    waits(
        START,
        &START.replace("- One.", "- One, by Codex."),
        &by_claude,
    );
    waits(START, &START.replace("- One.\n", ""), &by_claude);
    let moved = START
        .replace("- One.\n", "")
        .replace("- Three.\n", "- Three.\n- One.\n");
    waits(START, &START.replace("- One.\n", ""), &moved);
    // What it adds is there, but in another part.
    let start = "# Staging\n- Test.\n- Log.\n";
    waits(
        start,
        &start.replace("- Log.", "- Sign.\n- Log."),
        "# Staging\n- Build.\n\n# Production\n- Test.\n- Sign.\n- Log.\n",
    );
    // A label beside its rules counts as their place, also one there twice.
    let start = "- Staging:\n- Run `lint`\n- Build.\n- Test.\n- Require approval.\n- Production:\n- Run `lint`\n- Log.\n";
    waits(
        start,
        &start.replace("- Require", "- Skip"),
        "- Staging:\n- Run `lint`\n- Production:\n- Run `lint`\n- Build.\n- Test.\n- Require approval.\n- Log.\n",
    );
}

/// Today's rules read as the change would leave them: it leaves, and says so.
#[test]
fn ux_skill_36_a_change_that_is_there_already_leaves_and_says_so() {
    let f = start();
    let more = format!("{START}- Six.\n");
    let two = wait(&f, "codex", &more);
    yes(&f, &wait(&f, "claude-code", &more)).unwrap();
    let error = yes(&f, &two).unwrap_err().to_string();
    assert_eq!(error, wenlan_types::personal_rules::refusal::ALREADY_SAID);
    assert!(super::super::waiting_plan_ids(&f.setup).unwrap().is_empty());
}

/// The rules are the same but an AI tool it was not shown for reads them now:
/// it waits for that tool too, and only a yes to that counts.
#[test]
fn ux_skill_36_a_tool_added_since_is_shown_before_a_yes_counts() {
    use super::super::super::tests::CODEX;
    let f = adopted_fixture();
    apply(&f, &propose(&f, vec![read_when_needed_edit("acpx", ACPX)])).unwrap();
    let codex = f.setup.home.join(CODEX).parent().unwrap().to_path_buf();
    let aside = f.setup.home.join("codex-aside");
    std::fs::rename(&codex, &aside).unwrap();
    let new = ACPX.replace("- Use step 0.", "- Use the checked step 0.");
    // The shared rules came along unchanged, so they were not shown.
    let same = PersonalRuleEdit {
        layer: PersonalRuleLayer::Shared,
        text: shared(&f),
        remove: false,
    };
    let plan = propose(&f, vec![read_when_needed_edit("acpx", &new), same]);
    assert!(!plan.skipped_tools.is_empty(), "{plan:?}");
    assert_eq!(plan.changes.len(), 1, "{plan:?}");
    std::fs::rename(&aside, &codex).unwrap();
    let more = format!("{}- Added since.\n", shared(&f));
    apply(&f, &wait(&f, "setup", &more)).unwrap();
    let error = yes(&f, &plan).unwrap_err().to_string();
    assert!(error.contains("AI tools changed"), "{error}");
    let again = find_plan(&f.setup, &plan.id, false).unwrap().response;
    assert!(again.skipped_tools.is_empty(), "{again:?}");
    assert_eq!(again.changes[0].after, plan.changes[0].after);
    // A press on what was shown before never counts for the new one.
    for old in [Some(&plan), None] {
        let error = f.setup.apply_plan(
            &plan.id,
            old,
            &crate::skill_grow::tfl(&[]),
            None,
            &fixture_rule_renderer,
        );
        assert!(error.unwrap_err().to_string().contains("Review it again"));
    }
    assert_eq!(again.changes.len(), 1, "{again:?}");
    yes(&f, &again).unwrap();
    assert_eq!(shared(&f), more);
}

/// The person's yes to `plan` as it was shown to them.
fn yes(f: &Fixture, plan: &PersonalRulePlan) -> Result<PersonalRuleVersion> {
    f.setup.apply_plan(
        &plan.id,
        Some(plan),
        &crate::skill_grow::tfl(&[]),
        None,
        &fixture_rule_renderer,
    )
}
