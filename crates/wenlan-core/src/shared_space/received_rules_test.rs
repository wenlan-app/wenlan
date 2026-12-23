// SPDX-License-Identifier: Apache-2.0
//! What a teammate's computer keeps of the team Rules it received.

use super::*;
use wenlan_types::team::{TeamInfo, TeamMe, TeamMemberRules, TeamRole};

const URL: &str = "http://team.test:7879";
const KEY: &str = "fixture-key";
const REMOTE: &str = "https://example.com/fixture/app.git";
const KEY_LIKE: &str = "- API_KEY=sk-abcdefghijklmnopqrstuvwxyz1234567890\n";

fn me(member_id: &str) -> TeamMe {
    TeamMe {
        member_id: member_id.into(),
        name: "Reader".into(),
        spaces: Vec::new(),
        library_spaces: Vec::new(),
        library_access: None,
        app_read_only: None,
        has_write_grant: None,
        team: Some(TeamInfo {
            id: "team-1".into(),
            name: Some("Fixture team".into()),
        }),
        role: TeamRole::Member,
        admin: false,
        signed_in_with: None,
        accounts: Vec::new(),
    }
}

fn scope(space: &str, markdown: &str, repo: Option<&str>) -> TeamMemberRulesScope {
    TeamMemberRulesScope {
        space: space.into(),
        space_id: (space != rulesync_team::SPACE).then(|| format!("id-{space}")),
        repo_id: repo.and_then(rulesync_team::repo_identity),
        markdown: markdown.into(),
        revision: "a".repeat(64),
        approved_at: Some("2026-12-09T00:00:00Z".into()),
        locked: Vec::new(),
    }
}

fn rules(scopes: Vec<TeamMemberRulesScope>) -> RulesAnswer {
    RulesAnswer::Rules(TeamMemberRules {
        skill_offers: Vec::new(),
        team: "Fixture team".into(),
        etag: "b".repeat(64),
        scopes,
        offers: Vec::new(),
        skill_scopes: Vec::new(),
    })
}

struct Member {
    _dir: tempfile::TempDir,
    settings: std::path::PathBuf,
}

fn member() -> Member {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join(super::super::SETTINGS_FILE);
    super::super::remember_membership(&settings, URL, KEY, &me("m1")).unwrap();
    Member {
        _dir: dir,
        settings,
    }
}

impl Member {
    fn answer(&self, answer: Result<RulesAnswer, SyncError>, at: &str) {
        keep(&self.settings, URL, KEY, "m1", answer, at.into()).unwrap();
    }

    fn team(&self) -> TeamRulesReceivedTeam {
        let mut teams = received_rules_at(&self.settings, &BTreeSet::new())
            .unwrap()
            .teams;
        assert_eq!(teams.len(), 1, "{teams:?}");
        teams.remove(0)
    }

    fn etag(&self) -> Option<String> {
        load(&self.settings, URL).unwrap().unwrap().etag
    }
}

/// Received pages stay while the server cannot be reached, and say so; a
/// 304 keeps them and says when the server last answered.
#[test]
fn received_rules_stay_while_the_server_is_away() {
    let m = member();
    let empty = m.team();
    assert_eq!(empty.team.as_deref(), Some("Fixture team"));
    assert!(empty.scopes.is_empty() && empty.fetched_at.is_none() && !empty.reachable);
    assert!(empty.not_asked);
    // Asked while the server is away, before anything was ever received.
    mark_unreachable(&m.settings, URL);
    assert!(!m.team().not_asked && !m.team().reachable);

    m.answer(
        Ok(rules(vec![
            scope("Roadmap", "- Ship behind a flag.\n", None),
            scope(rulesync_team::SPACE, "- Write the test first.\n", None),
        ])),
        "t1",
    );
    let team = m.team();
    assert!(team.reachable);
    assert_eq!(team.fetched_at.as_deref(), Some("t1"));
    assert_eq!(team.scopes.len(), 2);
    assert_eq!(team.scopes[0].place, TeamRulesPlace::Everywhere);
    assert_eq!(m.etag(), Some("b".repeat(64)));

    m.answer(Err(SyncError::Unavailable("away".into())), "t2");
    let away = m.team();
    assert!(!away.reachable && !away.not_asked);
    assert_eq!(away.fetched_at.as_deref(), Some("t1"));
    assert_eq!(away.scopes, team.scopes);
    mark_unreachable(&m.settings, URL);
    assert_eq!(m.team(), away);

    m.answer(Ok(RulesAnswer::Unchanged), "t3");
    let back = m.team();
    assert!(back.reachable);
    assert_eq!(back.fetched_at.as_deref(), Some("t3"));
    assert_eq!(back.scopes, team.scopes);
}

/// A refused or removed key, and leaving the team, take the received pages
/// away.
#[test]
fn received_rules_are_cleared_on_revoke_and_leave() {
    for error in [
        SyncError::Revoked("removed".into()),
        SyncError::Refused("refused".into()),
    ] {
        let m = member();
        m.answer(Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])), "t1");
        m.answer(Err(error), "t2");
        let team = m.team();
        assert!(
            team.scopes.is_empty() && team.fetched_at.is_none(),
            "{team:?}"
        );
    }

    // The follow round's refusal of the key on `/me`.
    let m = member();
    m.answer(Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])), "t1");
    super::super::clear_team_rule_layer(&m.settings, URL, KEY, None).unwrap();
    assert!(m.team().scopes.is_empty());

    let m = member();
    m.answer(Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])), "t1");
    super::super::forget_membership(&m.settings, URL).unwrap();
    assert!(received_rules_at(&m.settings, &BTreeSet::new())
        .unwrap()
        .teams
        .is_empty());
    assert_eq!(load(&m.settings, URL).unwrap(), None);

    // Another member's key on the same server does not see them.
    let m = member();
    m.answer(Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])), "t1");
    super::super::remember_membership(&m.settings, URL, "other-key", &me("m2")).unwrap();
    assert!(m.team().scopes.is_empty());
}

/// A page with a key-like line, or larger than a stored page version may
/// be, is kept out without its text; the other pages are kept.
#[test]
fn key_like_and_oversized_pages_are_kept_out() {
    let m = member();
    let big = format!("- {}\n", "x".repeat(remote::MAX_VERSION_BYTES));
    m.answer(
        Ok(rules(vec![
            scope("Zeta", "- Small enough.\n", None),
            scope("Deploy", KEY_LIKE, None),
            scope("Alpha", &big, None),
            scope(rulesync_team::SPACE, "- Everywhere.\n", None),
        ])),
        "t1",
    );
    let team = m.team();
    let kept: Vec<_> = team.scopes.iter().map(|s| s.markdown.as_str()).collect();
    assert_eq!(kept, ["- Everywhere.\n", "- Small enough.\n"], "{team:?}");
    let refused: Vec<_> = team
        .refused
        .iter()
        .map(|scope| match &scope.place {
            TeamRulesPlace::Project { space, .. } => (space.as_str(), scope.reason),
            TeamRulesPlace::Everywhere => ("everywhere", scope.reason),
        })
        .collect();
    assert_eq!(
        refused,
        [
            ("Alpha", TeamRulesRefusal::TooLarge),
            ("Deploy", TeamRulesRefusal::KeyLike),
        ]
    );
    let stored = std::fs::read_to_string(file_for(&m.settings, URL)).unwrap();
    assert!(
        !stored.contains("sk-abcdef") && !stored.contains("xxxx"),
        "a refused page's text is not kept"
    );
}

/// A project page says whether this computer has its repository: by a Space
/// bound to it here, or a repository the caller names.
#[test]
fn a_project_page_says_whether_its_repository_is_here() {
    let m = member();
    m.answer(
        Ok(rules(vec![
            scope("Linked", "- a\n", Some(REMOTE)),
            scope(
                "Elsewhere",
                "- b\n",
                Some("https://example.com/fixture/other.git"),
            ),
            scope("Unlinked", "- c\n", None),
        ])),
        "t1",
    );
    let repository = |team: &TeamRulesReceivedTeam, name: &str| {
        team.scopes
            .iter()
            .find_map(|scope| match &scope.place {
                TeamRulesPlace::Project { space, repository } if space == name => Some(*repository),
                _ => None,
            })
            .unwrap()
    };
    let team = m.team();
    assert_eq!(repository(&team, "Linked"), TeamRulesRepository::NotHere);
    assert_eq!(
        repository(&team, "Unlinked"),
        TeamRulesRepository::NotLinked
    );

    std::fs::write(
        m.settings.with_file_name("repo-wiki.json"),
        serde_json::to_vec(&serde_json::json!({"bindings": [{
            "space": "Mine", "repo_root": "/tmp/fixture", "folder": "wiki", "remote_url": REMOTE
        }]}))
        .unwrap(),
    )
    .unwrap();
    let team = m.team();
    assert_eq!(repository(&team, "Linked"), TeamRulesRepository::Here);
    assert_eq!(repository(&team, "Elsewhere"), TeamRulesRepository::NotHere);

    let here =
        BTreeSet::from([
            rulesync_team::repo_identity("https://example.com/fixture/other.git").unwrap(),
        ]);
    let team = received_rules_at(&m.settings, &here)
        .unwrap()
        .teams
        .remove(0);
    assert_eq!(repository(&team, "Elsewhere"), TeamRulesRepository::Here);
}

/// The person leaves the team while a fetch is on its way: its answer is
/// not kept, and nothing is shown for a team this computer is no longer on.
#[test]
fn an_answer_after_leaving_the_team_is_not_kept() {
    let m = member();
    super::super::forget_membership(&m.settings, URL).unwrap();
    keep(
        &m.settings,
        URL,
        KEY,
        "m1",
        Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])),
        "t1".into(),
    )
    .unwrap();
    assert!(received_rules_at(&m.settings, &BTreeSet::new())
        .unwrap()
        .teams
        .is_empty());
    assert!(!std::fs::read_to_string(&m.settings)
        .unwrap()
        .contains("A rule."));
    assert!(!m.settings.with_file_name("team-rules-received").exists());
}

/// An answer to an older key, or to another member than the one this
/// computer is now, does not replace what the current membership received.
#[test]
fn an_answer_to_an_older_key_or_member_is_not_kept() {
    let m = member();
    let kept = |key: &str, member_id: &str, text: &str| {
        keep(
            &m.settings,
            URL,
            key,
            member_id,
            Ok(rules(vec![scope("Roadmap", text, None)])),
            "t1".into(),
        )
        .unwrap();
    };
    kept(KEY, "m1", "- Current.\n");
    // Another member id behind the same key: an answer from before the
    // membership changed.
    kept(KEY, "m2", "- Stale member.\n");
    // Joined again with a newer key while the old fetch was out.
    super::super::remember_membership(&m.settings, URL, "newer-key", &me("m1")).unwrap();
    kept(KEY, "m1", "- Stale key.\n");
    let team = m.team();
    let texts: Vec<_> = team.scopes.iter().map(|s| s.markdown.as_str()).collect();
    assert_eq!(texts, ["- Current.\n"], "{team:?}");
}

/// Pages together past what one page may be are all kept: only the stored
/// version limit applies, to each page.
#[test]
fn pages_are_not_capped_together() {
    let m = member();
    let page = format!("- {}\n", "x".repeat(200 * 1024));
    m.answer(
        Ok(rules(vec![
            scope(rulesync_team::SPACE, &page, None),
            scope("Alpha", &page, None),
            scope("Beta", &page, None),
        ])),
        "t1",
    );
    let team = m.team();
    assert_eq!(team.scopes.len(), 3, "{:?}", team.refused);
    assert!(team.refused.is_empty());
}

/// Each team's received Rules are in a file of their own under the data
/// root, named from the team's address, not in the sharing settings; the
/// file goes when the team's key is refused or the person leaves.
#[test]
fn received_rules_have_their_own_file() {
    let m = member();
    m.answer(Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])), "t1");
    let dir = m.settings.with_file_name("team-rules-received");
    let files = || -> Vec<String> {
        std::fs::read_dir(&dir)
            .map(|entries| {
                entries
                    .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default()
    };
    let names = files();
    assert_eq!(names.len(), 1, "{names:?}");
    let stem = names[0].strip_suffix(".json").unwrap();
    assert!(
        stem.len() == 64 && stem.bytes().all(|b| b.is_ascii_hexdigit()),
        "{stem}"
    );
    assert!(std::fs::read_to_string(dir.join(&names[0]))
        .unwrap()
        .contains("A rule."));
    let settings = std::fs::read_to_string(&m.settings).unwrap();
    assert!(
        !settings.contains("A rule.") && !settings.contains("received_rules"),
        "{settings}"
    );

    // Refused: that it was asked is kept, and nothing of the team's rules.
    m.answer(Err(SyncError::Revoked("removed".into())), "t2");
    for name in files() {
        let kept = std::fs::read_to_string(dir.join(name)).unwrap();
        assert!(!kept.contains("A rule.") && !kept.contains("Roadmap"));
    }

    let m = member();
    m.answer(Ok(rules(vec![scope("Roadmap", "- A rule.\n", None)])), "t1");
    super::super::forget_membership(&m.settings, URL).unwrap();
    assert!(
        std::fs::read_dir(m.settings.with_file_name("team-rules-received"))
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(true)
    );
}

/// UX-RULE-SHARE-3: the team-wide page is the team's Everywhere layer,
/// named after the team, until the person switches it off here; it is
/// still received and listed while off. Each Space's page is a project
/// layer with the same id a Space link to the team gives it.
#[test]
fn everywhere_rules_follow_the_switch_and_project_pages_go_to_checkouts() {
    let m = member();
    m.answer(
        Ok(rules(vec![
            scope(rulesync_team::SPACE, "- Write the test first.\n", None),
            scope("Roadmap", "- Ship behind a flag.\n", Some(REMOTE)),
        ])),
        "2026-12-09T10:00:00Z",
    );
    let layers = everywhere_layers(&m.settings).unwrap();
    assert_eq!(layers.len(), 1, "{layers:?}");
    assert_eq!(layers[0].name, "Fixture team");
    assert_eq!(layers[0].id, "team-1");
    assert_eq!(layers[0].markdown, "- Write the test first.\n");
    assert!(layers[0].project.is_none());

    let projects = project_layers(&m.settings).unwrap();
    assert_eq!(projects.len(), 1, "{projects:?}");
    let project = projects[0].project.as_ref().unwrap();
    assert_eq!(project.space, "Roadmap");
    assert_eq!(project.repo_id, rulesync_team::repo_identity(REMOTE));
    assert_eq!(
        projects[0].id,
        rulesync_team::layer_id("team-1", Some(project))
    );
    // Through the checkout path that reads project layers.
    assert!(rulesync_team::load_project_layers(&m.settings)
        .unwrap()
        .iter()
        .any(|layer| layer.markdown == "- Ship behind a flag.\n"));
    assert!(rulesync_team::load_layers(&m.settings)
        .unwrap()
        .iter()
        .all(|layer| layer.markdown != "- Write the test first.\n"));

    // Off: no layer, still received and listed as off. By name or address.
    assert!(everywhere_on(&m.settings, URL).unwrap());
    let off = set_everywhere(&m.settings, Some("fixture team"), false).unwrap();
    assert_eq!(
        (off.team.as_deref(), off.url.as_str(), off.on),
        (Some("Fixture team"), URL, false)
    );
    assert!(!everywhere_on(&m.settings, URL).unwrap());
    assert!(everywhere_layers(&m.settings).unwrap().is_empty());
    assert_eq!(project_layers(&m.settings).unwrap().len(), 1);
    let team = m.team();
    assert!(team.everywhere_off && team.scopes.len() == 2, "{team:?}");
    let off_file = std::fs::read_to_string(m.settings.with_file_name(EVERYWHERE_OFF)).unwrap();
    assert!(!off_file.contains("team.test"), "{off_file}");
    set_everywhere(&m.settings, Some(URL), true).unwrap();
    assert_eq!(everywhere_layers(&m.settings).unwrap().len(), 1);
    assert!(!m.settings.with_file_name(EVERYWHERE_OFF).exists());
    // One team: no name needed. A name of no team is refused.
    assert!(set_everywhere(&m.settings, None, true).is_ok());
    let error = set_everywhere(&m.settings, Some("Other team"), false).unwrap_err();
    assert!(
        error.to_string().contains("no team of that name"),
        "{error}"
    );
}

fn lock(heading: &str) -> wenlan_types::team::TeamRuleLock {
    wenlan_types::team::TeamRuleLock {
        heading: heading.into(),
        reason: wenlan_types::team::TeamLockReason::Safety,
        by: Some("Amy".into()),
        at: "2026-12-11T09:00:00Z".into(),
    }
}

/// UX-RULE-SHARE-9: the groups a team locked come with the page, stay in
/// the AI tools' files with the team's Everywhere rules off, and are listed
/// with why and who. A lock whose rule is not on the page once is dropped,
/// never invented; a project page's locks go with it to the checkout.
#[test]
fn ux_rule_share_9_locked_rules_stay_on_with_the_switch_off() {
    let m = member();
    let page = "# Rules\n\n## Never push to main\n- Open a pull request.\n\n## Style\n- Short.\n";
    let mut everywhere = scope(rulesync_team::SPACE, page, None);
    everywhere.locked = vec![lock("Never push to main"), lock("Gone rule")];
    let mut project = scope(
        "Roadmap",
        "## Keys\n- Ask first.\n\n## Flags\n- Ship behind one.\n",
        Some(REMOTE),
    );
    project.locked = vec![lock("Keys")];
    m.answer(Ok(rules(vec![everywhere, project])), "2026-12-11T10:00:00Z");

    let layers = everywhere_layers(&m.settings).unwrap();
    assert_eq!(layers.len(), 1, "{layers:?}");
    assert_eq!(layers[0].locked, vec![lock("Never push to main")]);
    let locked = locked_everywhere_layers(&m.settings).unwrap();
    assert_eq!(locked.len(), 1, "{locked:?}");
    assert_eq!(
        locked[0].markdown,
        "## Never push to main\n- Open a pull request.\n\n"
    );
    assert_eq!(locked[0].id, layers[0].id);
    let (open, held) = rulesync_team::split_locked(page, &layers[0].locked);
    assert_eq!(open, "# Rules\n\n## Style\n- Short.\n");
    assert_eq!(held, locked[0].markdown);
    assert_eq!(locked_everywhere_count(&m.settings, URL).unwrap(), 1);

    let team = m.team();
    let listed: Vec<_> = team
        .scopes
        .iter()
        .map(|scope| scope.locked.clone())
        .collect();
    assert_eq!(
        listed,
        vec![vec![lock("Never push to main")], vec![lock("Keys")]]
    );
    let projects = project_layers(&m.settings).unwrap();
    assert_eq!(projects[0].locked, vec![lock("Keys")]);

    // Off: the open rules go, the locked ones stay.
    set_everywhere(&m.settings, None, false).unwrap();
    assert!(everywhere_layers(&m.settings).unwrap().is_empty());
    assert_eq!(locked_everywhere_layers(&m.settings).unwrap(), locked);
    assert_eq!(locked_everywhere_count(&m.settings, URL).unwrap(), 1);

    // A heading repeated on the page, or a page Markdown cannot split the
    // same way, holds no lock: its rules stay ordinary team rules.
    let mut repeated = scope(rulesync_team::SPACE, "## A\n- one\n\n## A\n- two\n", None);
    repeated.locked = vec![lock("A")];
    let mut open_fence = scope(rulesync_team::SPACE, "## A\n- one\n```\n", None);
    open_fence.locked = vec![lock("A")];
    for page in [repeated, open_fence] {
        m.answer(Ok(rules(vec![page])), "2026-12-11T11:00:00Z");
        assert!(locked_everywhere_layers(&m.settings).unwrap().is_empty());
        assert!(m.team().scopes[0].locked.is_empty());
        assert!(m.team().scopes[0].inactive.is_empty());
    }
    // An admin still sees the lock that does not hold, to take it off.
    let admin = TeamMe {
        admin: true,
        ..me("m1")
    };
    super::super::remember_membership(&m.settings, URL, KEY, &admin).unwrap();
    let scope = m.team().scopes.remove(0);
    assert!(scope.locked.is_empty(), "{scope:?}");
    assert_eq!(scope.inactive, vec![lock("A")]);
}

/// The computer that hosts a team keeps none of that team's received
/// rules as its own (no duplicates of the owner's rules), and a Space-only
/// member, whose answer has no team-wide page, gets no Everywhere layer.
#[test]
fn the_host_and_a_space_only_member_get_no_everywhere_layer() {
    let m = member();
    m.answer(
        Ok(rules(vec![scope(
            "Roadmap",
            "- Ship behind a flag.\n",
            None,
        )])),
        "t1",
    );
    assert!(everywhere_layers(&m.settings).unwrap().is_empty());

    m.answer(
        Ok(rules(vec![scope(
            rulesync_team::SPACE,
            "- Write the test first.\n",
            None,
        )])),
        "t2",
    );
    assert_eq!(everywhere_layers(&m.settings).unwrap().len(), 1);
    // This computer is the team's server.
    std::fs::write(
        rulesync_team::team_path(&m.settings),
        serde_json::json!({"format": 1, "id": "team-1", "members": []}).to_string(),
    )
    .unwrap();
    assert!(everywhere_layers(&m.settings).unwrap().is_empty());
    assert!(project_layers(&m.settings).unwrap().is_empty());
}

/// A computer that reaches a team only through a Space linked to the team
/// server (no membership kept) gets that team's Everywhere rules in its
/// tools' files too, under the same switch: they no longer go to checkouts,
/// so they must not silently disappear (UX-RULE-SHARE-3).
#[test]
fn a_space_linked_team_without_membership_gets_its_everywhere_layer() {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join(super::super::SETTINGS_FILE);
    let layer = |markdown: &str| {
        serde_json::json!({
            "id": rulesync_team::layer_id("team-1", None),
            "name": "Linked team",
            "markdown": markdown,
            "revision": "c".repeat(64),
            "synced_at": "2026-12-08T00:00:00Z",
        })
    };
    let write = |markdown: &str| {
        std::fs::write(
            &settings,
            serde_json::json!({
                "spaces": {"Team": {
                    "member_id": "m1",
                    "member_name": "Reader",
                    "folder": "/tmp/team",
                    "host": {"url": URL, "key": KEY, "space": rulesync_team::SPACE},
                }},
                "team_rules": {URL: {rulesync_team::SPACE: layer(markdown)}},
            })
            .to_string(),
        )
        .unwrap();
    };
    write("- Linked rule.\n");
    let layers = everywhere_layers(&settings).unwrap();
    assert_eq!(layers.len(), 1, "{layers:?}");
    assert_eq!(layers[0].name, "Linked team");
    assert!(layers[0].markdown.contains("Linked rule."), "{layers:?}");
    // Its rules go to no checkout as a project's rules.
    assert!(project_layers(&settings).unwrap().is_empty());
    // The same switch turns it off and on, by its name.
    set_everywhere(&settings, Some("Linked team"), false).unwrap();
    assert!(everywhere_layers(&settings).unwrap().is_empty());
    // It is listed among the received teams, with the switch it has.
    let listed = received_rules_at(&settings, &BTreeSet::new()).unwrap();
    assert_eq!(listed.teams.len(), 1, "{listed:?}");
    let team = &listed.teams[0];
    assert_eq!(team.team.as_deref(), Some("Linked team"));
    assert_eq!(team.url, URL);
    assert!(team.everywhere_off, "{team:?}");
    assert_eq!(team.scopes.len(), 1, "{team:?}");
    assert_eq!(team.scopes[0].place, TeamRulesPlace::Everywhere);
    assert!(team.scopes[0].markdown.contains("Linked rule."), "{team:?}");
    set_everywhere(&settings, None, true).unwrap();
    assert_eq!(everywhere_layers(&settings).unwrap().len(), 1);
    assert!(
        !received_rules_at(&settings, &BTreeSet::new())
            .unwrap()
            .teams[0]
            .everywhere_off
    );
    // An empty page gives no section.
    write("  \n");
    assert!(everywhere_layers(&settings).unwrap().is_empty());
    assert!(received_rules_at(&settings, &BTreeSet::new())
        .unwrap()
        .teams
        .is_empty());
}

/// Received skills are kept only when they pass the team's checks again:
/// one whose SKILL.md sets more than its name and description, or with a
/// file that starts `#!`, is dropped alone. Skills in a place with no
/// rules give no Rules page and nothing for a checkout.
#[test]
fn received_skills_outside_the_shared_format_are_dropped() {
    use crate::skill_registry::project_sync;
    use wenlan_types::team::{TeamMemberSkillScope, TeamProjectSkillFile, TeamSharedSkill};

    let good = |name: &str| {
        let files = std::collections::BTreeMap::from([(
            "SKILL.md".to_string(),
            format!("---\nname: {name}\ndescription: A step\n---\nDo it.\n").into_bytes(),
        )]);
        let skill = project_sync::shareable(name, &files).unwrap();
        TeamSharedSkill {
            name: skill.name,
            revision: "c".repeat(64),
            approved_at: None,
            files: skill.files,
        }
    };
    let mut extra = good("extra");
    extra.files[0].text = extra.files[0]
        .text
        .replacen("---\n", "---\nallowed-tools: Bash\n", 1);
    let mut shebang = good("shebang");
    shebang.files.push(TeamProjectSkillFile {
        path: "run.md".into(),
        text: "#!/bin/sh\necho hi\n".into(),
    });
    let m = member();
    m.answer(
        Ok(RulesAnswer::Rules(TeamMemberRules {
            skill_offers: Vec::new(),
            team: "Fixture team".into(),
            etag: "b".repeat(64),
            scopes: Vec::new(),
            offers: Vec::new(),
            skill_scopes: vec![
                TeamMemberSkillScope {
                    space: rulesync_team::SPACE.into(),
                    space_id: None,
                    repo_id: None,
                    skills: vec![good("ship"), extra, shebang],
                },
                TeamMemberSkillScope {
                    space: "Roadmap".into(),
                    space_id: Some("id-Roadmap".into()),
                    repo_id: rulesync_team::repo_identity(REMOTE),
                    skills: vec![good("review")],
                },
            ],
        })),
        "t1",
    );
    let kept = load(&m.settings, URL).unwrap().unwrap();
    let names: Vec<(&str, Vec<&str>)> = kept
        .skill_scopes
        .iter()
        .map(|place| {
            (
                place.space.as_str(),
                place
                    .skills
                    .iter()
                    .map(|skill| skill.name.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        names,
        [
            (rulesync_team::SPACE, vec!["ship"]),
            ("Roadmap", vec!["review"])
        ]
    );
    assert!(project_layers(&m.settings).unwrap().is_empty());
    assert!(everywhere_layers(&m.settings).unwrap().is_empty());
    assert!(m.team().scopes.is_empty());
}

/// UX-SKILL-SHARE-2: Everywhere skills follow the team's Everywhere switch,
/// one project's skills go to the repository its Space is linked to, and
/// the listing says where each applies. A skill with a key-like line is
/// kept out with the reason and never by name; a place holds no more
/// skills than one place may share.
#[test]
fn received_skills_follow_the_switch_and_key_like_ones_are_kept_out() {
    use crate::skill_registry::project_sync;
    use wenlan_types::team::{TeamMemberSkillScope, TeamSharedSkill};

    let good = |name: &str, body: &str| {
        let files = std::collections::BTreeMap::from([(
            "SKILL.md".to_string(),
            format!("---\nname: {name}\ndescription: A step\n---\n{body}").into_bytes(),
        )]);
        let skill = project_sync::shareable(name, &files).unwrap();
        TeamSharedSkill {
            name: skill.name,
            revision: "c".repeat(64),
            approved_at: None,
            files: skill.files,
        }
    };
    let mut key_like = good("leaky", "Do it.\n");
    key_like.files[0].text.push_str(KEY_LIKE);
    let (most, _) = rulesync_team::skills::PLACE_LIMITS;
    let mut many: Vec<_> = (0..=most)
        .map(|n| good(&format!("step-{n:02}"), "Do it.\n"))
        .collect();
    many.push(key_like);
    let m = member();
    m.answer(
        Ok(RulesAnswer::Rules(TeamMemberRules {
            skill_offers: Vec::new(),
            team: "Fixture team".into(),
            etag: "b".repeat(64),
            scopes: vec![scope(
                rulesync_team::SPACE,
                "- Write the test first.\n",
                None,
            )],
            offers: Vec::new(),
            skill_scopes: vec![
                TeamMemberSkillScope {
                    space: rulesync_team::SPACE.into(),
                    space_id: None,
                    repo_id: None,
                    skills: many,
                },
                TeamMemberSkillScope {
                    space: "Roadmap".into(),
                    space_id: Some("id-Roadmap".into()),
                    repo_id: rulesync_team::repo_identity(REMOTE),
                    skills: vec![good("review", "Read it twice.\n")],
                },
                TeamMemberSkillScope {
                    space: "Unlinked".into(),
                    space_id: Some("id-Unlinked".into()),
                    repo_id: None,
                    skills: vec![good("draft", "Draft it.\n")],
                },
            ],
        })),
        "t1",
    );
    let everywhere = everywhere_skills(&m.settings).unwrap();
    assert_eq!(everywhere.len(), most, "{everywhere:?}");
    assert!(everywhere
        .iter()
        .all(|skill| skill.team_name == "Fixture team"
            && skill.repo_id.is_none()
            && skill.skill.name != "leaky"));
    let projects = project_skills(&m.settings).unwrap();
    assert_eq!(
        projects
            .iter()
            .map(|skill| (skill.skill.name.as_str(), skill.repo_id.clone()))
            .collect::<Vec<_>>(),
        [("review", rulesync_team::repo_identity(REMOTE))]
    );

    let team = m.team();
    assert_eq!(team.skills.len(), most + 2, "{team:?}");
    assert!(team.skills.iter().any(|skill| skill.name == "review"
        && matches!(&skill.place, TeamRulesPlace::Project { space, .. } if space == "Roadmap")));
    // The listing carries what the web tile and tab show (UX-SKILL-SHARE-3).
    let review = team
        .skills
        .iter()
        .find(|skill| skill.name == "review")
        .unwrap();
    assert_eq!(review.description.as_deref(), Some("A step"));
    assert!(review
        .text
        .as_deref()
        .is_some_and(|text| text.starts_with("---\nname: review\n")));
    let mut reasons: Vec<_> = team
        .refused_skills
        .iter()
        .map(|refused| (refused.place.clone(), refused.reason))
        .collect();
    reasons.sort_by_key(|(_, reason)| format!("{reason:?}"));
    assert_eq!(
        reasons,
        [
            (TeamRulesPlace::Everywhere, TeamSkillRefusal::KeyLike),
            (TeamRulesPlace::Everywhere, TeamSkillRefusal::PlaceFull),
        ]
    );
    let file = std::fs::read_to_string(file_for(&m.settings, URL)).unwrap();
    assert!(
        !file.contains("leaky") && !file.contains("sk-abc"),
        "{file}"
    );

    // Off: still received and listed, out of the Everywhere skills; the
    // project's skills stay.
    set_everywhere(&m.settings, None, false).unwrap();
    assert!(everywhere_skills(&m.settings).unwrap().is_empty());
    assert_eq!(project_skills(&m.settings).unwrap().len(), 1);
    assert_eq!(m.team().skills.len(), most + 2);
}
