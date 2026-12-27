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
    assert!(error.contains("Propose the change again."), "{error}");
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
        assert_eq!(apply(&f, &two).is_ok(), applies, "{text}");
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
