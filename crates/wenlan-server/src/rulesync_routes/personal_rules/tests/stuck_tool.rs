//! One stuck tool never blocks the others (docs/ux/spec.md, skip and list).
//!
//! Each case leaves Codex stuck for one real reason, then makes a shared
//! change. The change reaches Claude Code; Codex is listed with its reason
//! and the one step, nothing of Codex is written, and the Rules page status
//! names the same reason. The CLI and MCP print the plan itself, so the plan
//! entry is what they say.

use super::super::super::tests::{
    pullback_file, review_file, Fixture, CLAUDE, CODEX, SHARED_RULES as SHARED,
};
use super::{add_shared_line, adopted_fixture, apply, apply_without, open_codex_scope_card};
use std::fs;
use std::path::Path;
use wenlan_types::rulesync::{PullbackAction, RulesSetupCode as Code, RulesToolState};

const LINE: &str = "Shared for every tool.";
const REVIEW_STEP: &str = "Answer it with `wenlan rules review`.";

#[test]
fn ux_skill_40_removed_file_returned_after_preview_refuses_apply() {
    let f = adopted_fixture();
    let original = f.text(CODEX);
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    pullback_file(&f.sync_with(""), CODEX);
    let plan = add_shared_line(&f, LINE);
    assert_eq!(
        serde_json::to_value(&plan).unwrap()["also_does"][0]["tool"],
        "codexcli"
    );
    let claude = f.text(CLAUDE);
    f.write(CODEX, &original);
    refused_as_out_of_date(&f, &plan);
    assert_eq!(f.text(CLAUDE), claude);
    assert_eq!(f.text(CODEX), original);
}

#[test]
fn ux_skill_40_removed_card_answered_after_preview_refuses_apply() {
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    let card = pullback_file(&f.sync_with(""), CODEX);
    let plan = add_shared_line(&f, LINE);
    assert_eq!(
        serde_json::to_value(&plan).unwrap()["also_does"][0]["tool"],
        "codexcli"
    );
    review_file(&f, &card, PullbackAction::Revert, None).unwrap();
    let claude = f.text(CLAUDE);
    let codex = f.text(CODEX);
    refused_as_out_of_date(&f, &plan);
    assert_eq!(f.text(CLAUDE), claude);
    assert_eq!(f.text(CODEX), codex);
}

/// Apply is refused because the plan no longer matches, and its card waits
/// again as it is now.
fn refused_as_out_of_date(f: &Fixture, plan: &super::PersonalRulePlan) {
    let error = apply(f, plan).unwrap_err();
    assert!(
        error.to_string().contains("This change is still waiting."),
        "{error:#}"
    );
    let held = super::super::find_plan(&f.setup, &plan.id, false).unwrap();
    assert!(held.response.also_does.is_empty(), "{:?}", held.response);
}

/// The yes is bound to what was shown: a client shown the plan without its
/// steps cannot apply it with them, and the card stays.
#[test]
fn ux_skill_40_plan_shown_without_steps_cannot_apply_with_them() {
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    pullback_file(&f.sync_with(""), CODEX);
    let plan = add_shared_line(&f, LINE);
    assert!(!plan.needs_steps, "{plan:?}");
    let error = f
        .setup
        .apply_plan(
            &plan.id,
            Some(&plan.without_steps()),
            &crate::skill_grow::tfl(&[]),
            None,
            &super::fixture_rule_renderer,
        )
        .unwrap_err()
        .to_string();
    assert!(error.contains("not the one you reviewed"), "{error}");
    assert!(!f.setup.home.join(CODEX).exists());
    assert!(!f.text(CLAUDE).contains(LINE));
}

/// The terminal's "without": the person saw the steps and left them out.
#[test]
fn ux_skill_40_full_plan_answered_without_skips_the_steps() {
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    pullback_file(&f.sync_with(""), CODEX);
    let plan = add_shared_line(&f, LINE);
    f.setup
        .apply_plan_answered(
            &plan.id,
            Some(&plan),
            &crate::skill_grow::tfl(&[]),
            None,
            super::super::Answer::default(),
            &super::fixture_rule_renderer,
        )
        .unwrap();
    assert!(f.text(CLAUDE).contains(LINE));
    assert!(!f.setup.home.join(CODEX).exists());
}

/// A removed file whose new text cannot be made is skipped and listed, as
/// before the step existed: no step, and the others still get the change.
#[test]
fn ux_skill_40_file_that_cannot_be_put_back_is_skipped_not_listed_as_a_step() {
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    pullback_file(&f.sync_with(""), CODEX);
    let manifest = f.setup.load_if_present().unwrap().unwrap();
    let edits = super::canonical_edits(vec![super::PersonalRuleEdit {
        layer: super::PersonalRuleLayer::Shared,
        text: format!("{}{LINE}\n", manifest.master.shared),
        remove: false,
    }])
    .unwrap();
    let plan = f
        .setup
        .prepare_rule_plan(
            &manifest,
            &edits,
            &crate::skill_grow::tfl(&[]),
            None,
            &|tool, text| {
                anyhow::ensure!(tool != "codexcli", "no renderer");
                super::fixture_rule_renderer(tool, text)
            },
        )
        .unwrap()
        .plan;
    assert!(
        plan.also_does.is_empty() && plan.blocked_tools.is_empty(),
        "{plan:?}"
    );
    assert_eq!(plan.skipped_tools.len(), 1, "{plan:?}");
    assert_eq!(plan.skipped_tools[0].tool, "codexcli");
    assert!(
        plan.changes
            .iter()
            .all(|change| !change.affected_tools.iter().any(|tool| tool == "codexcli")),
        "{plan:?}"
    );
}

/// What Codex's rule file is on disk, read without following a link.
#[derive(Debug, PartialEq, Eq)]
struct OnDisk {
    link: Option<std::path::PathBuf>,
    mode: Option<u32>,
    bytes: Option<Vec<u8>>,
}

fn on_disk(home: &Path) -> Option<OnDisk> {
    let path = home.join(CODEX);
    let meta = fs::symlink_metadata(&path).ok()?;
    #[cfg(unix)]
    let mode = {
        use std::os::unix::fs::PermissionsExt;
        Some(meta.permissions().mode())
    };
    #[cfg(not(unix))]
    let mode = {
        let _ = &meta;
        None
    };
    Some(OnDisk {
        link: fs::read_link(&path).ok(),
        mode,
        bytes: fs::read(&path).ok(),
    })
}

/// What the plan must do with Codex, and where the Rules page says why.
#[derive(Debug, Clone, Copy)]
enum Codex {
    /// Skipped; its card on the Rules page says why.
    SkippedWithCard,
    /// Skipped; its row carries this reason and a status note says why.
    SkippedWithNote(Code),
    /// It keeps its own version: not part of the change at all.
    Kept,
    /// Listed under "Also does"; "Apply without these" skips it exactly as
    /// `SkippedWithCard` (UX-SKILL-40).
    ListedWithCard,
}

/// The shared change goes through for Claude Code; Codex stays as it is.
/// A skipped Codex is listed once with a reason that is exactly the words
/// the Rules page shows for it, plus the one step.
fn assert_skipped_and_listed(f: &Fixture, expect: Codex) {
    let before = on_disk(&f.setup.home);
    let plan = add_shared_line(f, LINE);
    assert!(
        plan.blocked_tools.is_empty(),
        "nothing blocks the plan: {plan:?}"
    );
    assert!(
        !plan.unmanaged_tools.iter().any(|tool| tool == "codexcli"),
        "a skipped tool is never listed as unmanaged: {plan:?}"
    );
    let without = matches!(expect, Codex::ListedWithCard);
    // "Apply without these" lists each step's tool as skipped, as the CLI does.
    assert_eq!(plan.also_does.is_empty(), !without, "{plan:?}");
    let skipped = plan.skipped_after(without);
    let named: Vec<&str> = skipped
        .iter()
        .filter(|skipped| skipped.tool == "codexcli")
        .map(|skipped| skipped.reason.as_str())
        .collect();
    let kept = plan.kept_tools.iter().any(|tool| tool == "codexcli");
    match expect {
        Codex::Kept => assert!(kept && named.is_empty(), "Codex is kept: {plan:?}"),
        _ => assert!(
            !kept && named.len() == 1 && skipped.len() == 1,
            "only Codex is skipped, once: {plan:?}"
        ),
    }
    let changes = plan
        .changes
        .iter()
        .flat_map(|change| &change.affected_tools);
    assert!(changes.clone().any(|tool| tool == "claudecode"), "{plan:?}");
    assert_eq!(
        changes.clone().any(|tool| tool == "codexcli"),
        without,
        "{plan:?}"
    );

    let applied = if without {
        apply_without(f, &plan)
    } else {
        apply(f, &plan)
    };
    assert!(applied.is_ok(), "the others still get it: {applied:?}");
    let claude = f.text(CLAUDE);
    assert_eq!(claude.matches(LINE).count(), 1, "{claude}");
    assert_eq!(on_disk(&f.setup.home), before, "Codex untouched by apply");
    f.sync_with("");
    assert_eq!(on_disk(&f.setup.home), before, "Codex untouched by sync");

    let status = f.setup.status().unwrap();
    let row = |id: &str| {
        status
            .tools
            .iter()
            .find(|row| row.tool.id == id)
            .unwrap_or_else(|| panic!("{status:?}"))
    };
    assert_eq!(
        row("claude-code").state,
        RulesToolState::UpToDate,
        "{status:?}"
    );
    let codex_card = || {
        status
            .proposals
            .iter()
            .find(|card| card.files.iter().any(|file| file.ends_with(CODEX)))
    };
    match expect {
        Codex::Kept => {
            assert_eq!(
                row("codex").reason_code,
                Some(Code::RuleFileOwnVersion),
                "{status:?}"
            );
        }
        Codex::SkippedWithCard | Codex::ListedWithCard => {
            assert_eq!(
                row("codex").state,
                RulesToolState::NeedsReview,
                "{status:?}"
            );
            let card = codex_card().unwrap_or_else(|| panic!("Codex has a card: {status:?}"));
            let reason = card.reason.trim_end();
            assert!(!reason.is_empty(), "{card:?}");
            let stop = if reason.ends_with('.') { "" } else { "." };
            assert_eq!(named[0], format!("{reason}{stop} {REVIEW_STEP}"));
        }
        Codex::SkippedWithNote(code) => {
            assert_eq!(
                row("codex").state,
                RulesToolState::NeedsReview,
                "{status:?}"
            );
            assert_eq!(row("codex").reason_code, Some(code), "{status:?}");
            assert!(!named[0].is_empty());
            assert!(
                status.notes.iter().any(|note| note == named[0]),
                "the plan says exactly what a status note says ({:?}): {status:?}",
                named[0]
            );
        }
    }
}

#[test]
fn ux_skill_39_stuck_tool_a_waiting_card_on_its_rule_file() {
    let f = adopted_fixture();
    f.write(CODEX, &format!("{}Codex hand edit.\n", f.text(CODEX)));
    pullback_file(&f.sync_with(""), CODEX);
    assert_skipped_and_listed(&f, Codex::SkippedWithCard);
}

#[test]
fn ux_skill_39_stuck_tool_a_newer_hand_edit_after_an_open_card() {
    let f = adopted_fixture();
    open_codex_scope_card(&f);
    f.write(CODEX, &format!("{}Newer hand edit.\n", f.text(CODEX)));
    assert_skipped_and_listed(&f, Codex::SkippedWithCard);
}

#[cfg(unix)]
#[test]
fn ux_skill_39_stuck_tool_a_rule_file_linked_elsewhere() {
    let f = adopted_fixture();
    let path = f.setup.home.join(CODEX);
    let elsewhere = f.setup.home.join("elsewhere.md");
    fs::write(&elsewhere, f.text(CODEX)).unwrap();
    fs::remove_file(&path).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &path).unwrap();
    f.sync_with("");
    assert_skipped_and_listed(&f, Codex::SkippedWithNote(Code::RuleFileLinked));
    assert!(!fs::read_to_string(&elsewhere).unwrap().contains(LINE));
}

#[cfg(unix)]
#[test]
fn ux_skill_39_stuck_tool_an_unreadable_rule_file() {
    use std::os::unix::fs::PermissionsExt;
    /// Gives the file its mode back however the test ends.
    struct Readable(std::path::PathBuf);
    impl Drop for Readable {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o644));
        }
    }
    let f = adopted_fixture();
    let path = f.setup.home.join(CODEX);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
    let _readable = Readable(path.clone());
    if fs::read(&path).is_ok() {
        eprintln!("SKIPPED ux_skill_39_stuck_tool_an_unreadable_rule_file: running as root, so no file is unreadable");
        return;
    }
    f.sync_with("");
    assert_skipped_and_listed(&f, Codex::SkippedWithNote(Code::RuleFileUnreadable));
}

/// Not UTF-8 is its own reason, never "can't be read".
#[test]
fn ux_skill_39_stuck_tool_a_rule_file_that_is_not_utf8() {
    let f = adopted_fixture();
    let mut bytes = f.text(CODEX).into_bytes();
    bytes.extend_from_slice(b"\xff\xfe not text\n");
    fs::write(f.setup.home.join(CODEX), bytes).unwrap();
    f.sync_with("");
    assert_skipped_and_listed(&f, Codex::SkippedWithNote(Code::RuleEncoding));
}

#[test]
fn ux_skill_39_stuck_tool_a_kept_own_version() {
    let f = adopted_fixture();
    let card = open_codex_scope_card(&f);
    review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
    assert_skipped_and_listed(&f, Codex::Kept);
}

#[test]
fn ux_skill_39_stuck_tool_a_credential_in_its_rule_file() {
    let f = adopted_fixture();
    f.write(
        CODEX,
        &format!(
            "{}Token sk-directWriteFixture0123456789abcdef\n",
            f.text(CODEX)
        ),
    );
    f.sync_with("");
    assert_skipped_and_listed(&f, Codex::SkippedWithNote(Code::RuleFileCredential));
}

#[test]
fn ux_skill_39_stuck_tool_a_rule_file_removed_outside_wenlan() {
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    let card = pullback_file(&f.sync_with(""), CODEX);
    assert!(
        card.reason.contains("was removed outside Wenlan"),
        "{card:?}"
    );
    assert_skipped_and_listed(&f, Codex::ListedWithCard);
}

/// A scope card saved by 0.22.10, before cards asked to keep: that build had
/// already kept the edit, so Codex keeps its own version and the card goes.
#[test]
fn ux_skill_39_stuck_tool_a_card_from_0_22_10_keeps_its_own_version() {
    let f = adopted_fixture();
    open_codex_scope_card(&f);
    let mut manifest = f.setup.load().unwrap().unwrap();
    for review in manifest.scope_reviews.values_mut() {
        review.asks_to_keep = false;
    }
    f.setup.save(&manifest).unwrap();
    assert_skipped_and_listed(&f, Codex::Kept);
}

/// A line Codex added and shared stays known to Codex's record when a plan
/// removes it while Codex is skipped, so later plans and Codex's own card
/// still go through.
#[test]
fn ux_skill_39_stuck_tool_record_follows_a_shared_removal_while_skipped() {
    let f = adopted_fixture();
    f.write(CODEX, &format!("{}Codex added line.\n", f.text(CODEX)));
    let card = pullback_file(&f.sync_with(""), CODEX);
    review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
    let shared = f.setup.load().unwrap().unwrap().master.shared;
    assert!(shared.contains("Codex added line."), "{shared}");

    f.write(CODEX, &format!("{}Newer hand edit.\n", f.text(CODEX)));
    let card = pullback_file(&f.sync_with(""), CODEX);
    let plan = super::propose(
        &f,
        vec![super::PersonalRuleEdit {
            layer: super::PersonalRuleLayer::Shared,
            text: shared.replace("Codex added line.\n", ""),
            remove: false,
        }],
    );
    assert!(
        plan.skipped_tools.iter().any(|s| s.tool == "codexcli"),
        "{plan:?}"
    );
    apply(&f, &plan).unwrap();
    assert!(!f.text(CLAUDE).contains("Codex added line."));

    let next = add_shared_line(&f, LINE);
    assert!(next.blocked_tools.is_empty(), "{next:?}");
    apply(&f, &next).unwrap();
    review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
}

/// Codex edited again after its card: it needs review.
fn codex_needs_review(f: &Fixture) -> String {
    open_codex_scope_card(f);
    f.write(CODEX, &format!("{}Newer hand edit.\n", f.text(CODEX)));
    f.text(CODEX)
}

fn refused(f: &Fixture, edits: Vec<super::PersonalRuleEdit>) -> String {
    format!("{:#}", super::try_propose(f, edits).expect_err("refused"))
}

/// A change only the skipped tool would get is refused with its reason;
/// it is never listed as a tool Wenlan doesn't manage.
#[test]
fn ux_skill_39_stuck_tool_a_change_only_it_would_get_is_refused() {
    let f = adopted_fixture();
    let before = codex_needs_review(&f);
    let own = refused(
        &f,
        vec![super::PersonalRuleEdit {
            layer: super::PersonalRuleLayer::Tool {
                tool: "codexcli".into(),
            },
            text: "Only for Codex.\n".into(),
            remove: false,
        }],
    );
    let only = refused(
        &f,
        vec![super::read_when_needed_edit(
            "codex-only",
            "When: Before a release\nOnly: codexcli\n\nCheck the notes.\n",
        )],
    );
    for error in [own, only] {
        assert!(
            error.starts_with("Codex needs review first") && error.ends_with(REVIEW_STEP),
            "{error}"
        );
        // What an AI tool is told of it: the tool, never the file.
        assert_eq!(
            wenlan_types::personal_rules::refusal::needs_review_first(&error),
            Some("Codex needs review first, so this change can't reach it.")
        );
    }
    assert_eq!(f.text(CODEX), before);
}

/// An item the skipped tool points to can't be edited or removed under it.
#[test]
fn ux_skill_39_stuck_tool_a_read_when_needed_item_it_points_to_is_kept() {
    let f = adopted_fixture();
    apply(
        &f,
        &super::propose(
            &f,
            vec![super::read_when_needed_edit("pr-proof", super::PR_PROOF)],
        ),
    )
    .unwrap();
    let before = codex_needs_review(&f);
    let body = fs::read(super::body_file(&f, "pr-proof")).unwrap();
    for edit in [
        super::read_when_needed_edit(
            "pr-proof",
            "When: Before opening a pull request\n\nShow more evidence.\n",
        ),
        super::read_when_needed_removal("pr-proof"),
    ] {
        let error = refused(&f, vec![edit]);
        assert!(error.starts_with("Codex needs review first"), "{error}");
        assert!(
            error.ends_with("Answer it with `wenlan rules review`."),
            "names the step: {error}"
        );
    }
    assert_eq!(f.text(CODEX), before);
    assert_eq!(fs::read(super::body_file(&f, "pr-proof")).unwrap(), body);
}

/// The skipped tool kept its own version after the preview, and the change
/// could read on into another tool's own rules: it waits again, and the next
/// yes counts.
#[test]
fn ux_skill_39_stuck_tool_that_kept_its_own_version_after_the_preview_loses_no_change() {
    let f = adopted_fixture();
    codex_needs_review(&f);
    let plan = add_shared_line(&f, LINE);
    assert!(!plan.skipped_tools.is_empty(), "{plan:?}");
    let card = pullback_file(&f.sync_with(""), CODEX);
    review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
    let error = apply(&f, &plan).unwrap_err().to_string();
    assert!(error.contains("This change is still waiting."), "{error}");
    assert!(!f.text(CLAUDE).contains(LINE));
    let held = super::super::find_plan(&f.setup, &plan.id, false).unwrap();
    f.setup
        .apply_plan(
            &plan.id,
            Some(&held.response),
            &crate::skill_grow::tfl(&[]),
            None,
            &super::fixture_rule_renderer,
        )
        .unwrap();
    assert!(f.text(CLAUDE).contains(LINE));
    assert!(!f.text(CODEX).contains(LINE));
}

/// A shared change no tool would get, because every tool needs review, is
/// refused with each tool's reason and step, and nothing is written.
#[test]
fn ux_skill_39_stuck_tool_a_shared_change_when_every_tool_needs_review_is_refused() {
    let f = adopted_fixture();
    f.write(CLAUDE, &format!("{}Claude hand edit.\n", f.text(CLAUDE)));
    f.write(CODEX, &format!("{}Codex hand edit.\n", f.text(CODEX)));
    let status = f.sync_with("");
    pullback_file(&status, CLAUDE);
    pullback_file(&status, CODEX);
    let (claude, codex) = (f.text(CLAUDE), f.text(CODEX));
    let shared = f.setup.load().unwrap().unwrap().master.shared;
    let error = refused(
        &f,
        vec![super::PersonalRuleEdit {
            layer: super::PersonalRuleLayer::Shared,
            text: format!("{shared}{LINE}\n"),
            remove: false,
        }],
    );
    assert!(
        error.contains("need review first, so this change can't reach any tool."),
        "{error}"
    );
    assert_eq!(
        wenlan_types::personal_rules::refusal::needs_review_first(&error),
        Some("Claude Code and Codex need review first, so this change can't reach any tool.")
    );
    assert_eq!(
        wenlan_types::personal_rules::refusal::needs_review_first(
            "/a/secret/path needs review first, so this change can't reach it."
        ),
        None
    );
    for name in ["Claude Code: ", "Codex: "] {
        assert!(error.contains(name), "names each tool's reason: {error}");
    }
    assert_eq!(error.matches(REVIEW_STEP).count(), 2, "{error}");
    assert!(
        !error.contains("Your other tools get the change"),
        "{error}"
    );
    assert_eq!((f.text(CLAUDE), f.text(CODEX)), (claude, codex));
}

/// Apply after a tool started needing review since the preview (its file
/// was edited) changes nothing, and the change waits again, naming that tool.
#[test]
fn ux_skill_39_stuck_tool_needing_review_after_the_preview_keeps_the_change_waiting() {
    let f = adopted_fixture();
    let plan = add_shared_line(&f, LINE);
    assert!(plan.skipped_tools.is_empty(), "{plan:?}");
    f.write(CODEX, &format!("{}Codex hand edit.\n", f.text(CODEX)));
    pullback_file(&f.sync_with(""), CODEX);
    let error = apply(&f, &plan).expect_err("out of date");
    assert!(error.to_string().contains("This change is still waiting."));
    let held = super::super::find_plan(&f.setup, &plan.id, false).unwrap();
    assert_eq!(held.response.skipped_tools[0].tool, "codexcli");
    assert!(!f.text(CLAUDE).contains(LINE));
}

/// Once its card is answered, the skipped tool gets the shared line it
/// missed, once.
#[test]
fn ux_skill_39_stuck_tool_gets_the_skipped_line_once_its_card_is_answered() {
    let f = adopted_fixture();
    f.write(CODEX, &format!("{}Codex hand edit.\n", f.text(CODEX)));
    let card = pullback_file(&f.sync_with(""), CODEX);
    let plan = add_shared_line(&f, LINE);
    assert!(
        plan.skipped_tools.iter().any(|s| s.tool == "codexcli"),
        "{plan:?}"
    );
    apply(&f, &plan).unwrap();
    assert!(!f.text(CODEX).contains(LINE));
    review_file(&f, &card, PullbackAction::AllTools, None).unwrap();
    f.sync_with("");
    let codex = f.text(CODEX);
    assert_eq!(codex.matches(LINE).count(), 1, "{codex}");
    assert_eq!(codex.matches("Codex hand edit.").count(), 1, "{codex}");
    assert_eq!(f.text(CLAUDE).matches(LINE).count(), 1);
}

/// A real setup on 0.23: Claude Code keeps its own version, Codex and
/// Muse each have a "rule file was removed" card waiting, Gemini is healthy.
/// Moving a page rule and two older preferences into the shared rules
/// reaches Gemini, lists Claude Code as kept and the two removed files as
/// skipped with their reason and step, and is never refused.
#[test]
fn ux_skill_39_stuck_tool_a_page_move_with_one_kept_and_two_removed_files() {
    use super::super::super::tests::SHARED_RULES;
    use super::{page_rule, preference_rule, preview_page_move, PageRuleSnapshot};
    const MUSE: &str = ".config/muse/AGENTS.md";
    const GEMINI: &str = ".gemini/GEMINI.md";

    let f = Fixture::new();
    let shared = f.text(SHARED_RULES);
    for path in [MUSE, GEMINI] {
        fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        f.write(path, &shared);
    }
    f.adopt_from_plan();
    let generated = ["Use pnpm.".to_owned()];
    f.sync_generated(&generated);

    f.write(
        CLAUDE,
        &f.text(CLAUDE).replace("One rule.", "Claude's own rule."),
    );
    let card = pullback_file(&f.sync_generated(&generated), CLAUDE);
    review_file(&f, &card, PullbackAction::ToolOnly, None).unwrap();
    for path in [CODEX, MUSE] {
        fs::remove_file(f.setup.home.join(path)).unwrap();
    }
    let report = f.sync_generated(&generated);
    for path in [CODEX, MUSE] {
        let card = pullback_file(&report, path);
        assert_eq!(card.reason_code, Some(Code::RuleFileRemoved), "{card:?}");
    }
    let gemini_before = f.text(GEMINI);

    let snapshot = PageRuleSnapshot {
        rules: vec![
            page_rule(&generated[0], "rule-page", 3),
            preference_rule("Keep meeting notes short.", "mem_notes", 1),
            preference_rule("Answer in plain words.", "mem_plain", 2),
        ],
        revisions: std::collections::BTreeMap::from([("rule-page".into(), 1)]),
        ..Default::default()
    };
    let plan = preview_page_move(&f, snapshot.clone(), &generated);
    assert!(plan.blocked_tools.is_empty(), "nothing blocks: {plan:?}");
    assert!(
        plan.kept_tools.iter().any(|tool| tool == "claudecode"),
        "{plan:?}"
    );
    // Both are listed under "Also does"; "Apply without these" skips them
    // with the reason and step each step carries (UX-SKILL-40).
    assert!(plan.skipped_tools.is_empty(), "{plan:?}");
    let mut skipped: Vec<&str> = plan
        .also_does
        .iter()
        .map(|step| step.tool.as_str())
        .collect();
    skipped.sort_unstable();
    assert_eq!(skipped, ["codexcli", "musecode"], "{plan:?}");
    for skipped in &plan.also_does {
        assert!(
            skipped.reason.contains("was removed outside Wenlan")
                && skipped.reason.ends_with(REVIEW_STEP),
            "{skipped:?}"
        );
        assert_eq!(skipped.reason_code, Some(Code::RuleFileRemoved));
    }
    let reached: Vec<&String> = plan
        .changes
        .iter()
        .flat_map(|change| &change.affected_tools)
        .collect();
    assert!(reached.iter().any(|tool| *tool == "geminicli"), "{plan:?}");
    assert!(!reached.iter().any(|t| *t == "claudecode"), "{plan:?}");

    let applied = f.setup.apply_plan_answered(
        &plan.id,
        None,
        &crate::skill_grow::tfl(&generated),
        Some(snapshot),
        super::super::Answer {
            with_also: false,
            via: None,
        },
        &super::fixture_rule_renderer,
    );
    assert!(applied.is_ok(), "never refused: {applied:?}");
    f.sync_generated(&generated);
    let gemini = f.text(GEMINI);
    assert_ne!(gemini, gemini_before);
    assert!(gemini.contains("Keep meeting notes short."), "{gemini}");
    assert!(f.text(CLAUDE).contains("Claude's own rule."));
    assert!(!f.text(CLAUDE).contains("Keep meeting notes short."));
    for path in [CODEX, MUSE] {
        assert!(!f.setup.home.join(path).exists(), "{path}");
    }
}

/// The real shape the card was approved on: Codex's and Muse's rule files
/// were removed outside Wenlan, the other tools are healthy. One Apply makes
/// the change and puts both files back.
#[test]
fn ux_skill_40_real_shape_codex_and_muse_removed() {
    const MUSE: &str = ".config/muse/AGENTS.md";
    const GEMINI: &str = ".gemini/GEMINI.md";
    let f = Fixture::new();
    let shared = f.text(SHARED);
    for path in [MUSE, GEMINI] {
        fs::create_dir_all(f.setup.home.join(path).parent().unwrap()).unwrap();
        f.write(path, &shared);
    }
    f.adopt_from_plan();
    f.sync_with("");
    for path in [CODEX, MUSE] {
        fs::remove_file(f.setup.home.join(path)).unwrap();
    }
    let report = f.sync_with("");
    for path in [CODEX, MUSE] {
        pullback_file(&report, path);
    }
    let plan = add_shared_line(&f, "Always run tests before a PR.");
    let lines: Vec<&str> = plan
        .also_does
        .iter()
        .map(|step| step.line.as_str())
        .collect();
    assert_eq!(
        lines,
        [
            "Codex: puts back .codex/AGENTS.md (it was removed outside Wenlan)",
            "Muse Code: puts back .config/muse/AGENTS.md (it was removed outside Wenlan)",
        ],
        "{plan:?}"
    );
    assert!(plan.skipped_tools.is_empty(), "{plan:?}");
    let affected = &plan.changes[0].affected_tools;
    assert!(["codexcli", "musecode"]
        .iter()
        .all(|tool| affected.contains(&tool.to_string())));
    apply(&f, &plan).unwrap();
    for path in [CLAUDE, CODEX, MUSE, GEMINI] {
        assert!(
            f.text(path).contains("Always run tests before a PR."),
            "{path}"
        );
    }
    let status = f.setup.status().unwrap();
    assert!(status.proposals.is_empty() && status.in_sync, "{status:?}");
}

/// A removed tool listed under "Also does" next to a linked one, which is
/// still skipped with its reason.
#[cfg(unix)]
#[test]
fn ux_skill_40_removed_and_linked_in_one_plan() {
    const MUSE: &str = ".config/muse/AGENTS.md";
    let f = Fixture::new();
    let muse = f.setup.home.join(MUSE);
    fs::create_dir_all(muse.parent().unwrap()).unwrap();
    f.write(MUSE, &f.text(SHARED));
    f.adopt_from_plan();
    f.sync_with("");
    let elsewhere = f.setup.home.join("elsewhere.md");
    fs::write(&elsewhere, f.text(MUSE)).unwrap();
    fs::remove_file(&muse).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &muse).unwrap();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    f.sync_with("");
    let plan = add_shared_line(&f, LINE);
    let listed: Vec<&str> = plan
        .also_does
        .iter()
        .map(|step| step.tool.as_str())
        .collect();
    assert_eq!(listed, ["codexcli"], "{plan:?}");
    let skipped: Vec<&str> = plan
        .skipped_tools
        .iter()
        .map(|tool| tool.tool.as_str())
        .collect();
    assert_eq!(skipped, ["musecode"], "{plan:?}");
    assert_eq!(
        plan.skipped_tools[0].reason_code,
        Some(Code::RuleFileLinked)
    );
    // "Apply without these" lists them in today's order.
    let without: Vec<String> = plan
        .skipped_after(true)
        .into_iter()
        .map(|t| t.tool)
        .collect();
    assert_eq!(without, ["codexcli", "musecode"]);
    apply(&f, &plan).unwrap();
    assert!(f.text(CODEX).contains(LINE));
    assert!(!fs::read_to_string(elsewhere).unwrap().contains(LINE));
}

/// Only a lone removed file is put back: not when the tool's folder is gone
/// too, nor while an edit card on it waits.
#[test]
fn ux_skill_40_not_listed_without_its_folder_or_with_an_edit_card() {
    let folder_gone = adopted_fixture();
    fs::remove_dir_all(folder_gone.setup.home.join(CODEX).parent().unwrap()).unwrap();
    let edit_card = adopted_fixture();
    open_codex_scope_card(&edit_card);
    fs::remove_file(edit_card.setup.home.join(CODEX)).unwrap();
    for f in [folder_gone, edit_card] {
        f.sync_with("");
        let plan = add_shared_line(&f, LINE);
        assert!(plan.also_does.is_empty(), "{plan:?}");
        assert!(
            plan.skipped_tools.iter().any(|t| t.tool == "codexcli"),
            "{plan:?}"
        );
    }
}

/// A write that fails mid-apply changes nothing anywhere, and says which tool.
#[cfg(unix)]
#[test]
fn ux_skill_40_failed_put_back_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    struct ReadOnly(std::path::PathBuf);
    impl Drop for ReadOnly {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
    }
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    pullback_file(&f.sync_with(""), CODEX);
    let plan = add_shared_line(&f, LINE);
    assert_eq!(plan.also_does.len(), 1, "{plan:?}");
    let folder = f.setup.home.join(CODEX).parent().unwrap().to_path_buf();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let _guard = ReadOnly(folder.clone());
    let probe = folder.join("probe");
    if fs::write(&probe, "").is_ok() {
        let _ = fs::remove_file(probe);
        eprintln!("SKIPPED ux_skill_40_failed_put_back_changes_nothing: running as root, so no folder is read-only");
        return;
    }
    let claude = f.text(CLAUDE);
    let shared = f.text(SHARED);
    let error = format!("{:#}", apply(&f, &plan).unwrap_err());
    assert!(error.contains("AGENTS.md"), "{error}");
    assert_eq!(f.text(CLAUDE), claude);
    assert_eq!(f.text(SHARED), shared);
    assert!(!f.setup.home.join(CODEX).exists());
}

/// A change only the removed tool would get: "Apply without these" reaches
/// no tool and is refused with today's words, while Apply puts it back.
#[test]
fn ux_skill_40_without_these_a_change_only_for_it_is_refused() {
    let f = adopted_fixture();
    fs::remove_file(f.setup.home.join(CODEX)).unwrap();
    pullback_file(&f.sync_with(""), CODEX);
    let plan = super::propose(
        &f,
        vec![super::PersonalRuleEdit {
            layer: super::PersonalRuleLayer::Tool {
                tool: "codexcli".into(),
            },
            text: "Only for Codex.\n".into(),
            remove: false,
        }],
    );
    assert_eq!(plan.also_does.len(), 1, "{plan:?}");
    // The plan says so, so a client offers only Apply.
    assert!(plan.needs_steps, "{plan:?}");
    let error = super::apply_without(&f, &plan).unwrap_err().to_string();
    assert!(error.contains("was removed outside Wenlan"), "{error}");
    assert!(!f.setup.home.join(CODEX).exists());
    apply(&f, &plan).unwrap();
    assert!(f.text(CODEX).contains("Only for Codex."));
}
