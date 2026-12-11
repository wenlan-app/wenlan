// SPDX-License-Identifier: Apache-2.0
//! The team owner shares skills with the team (UX-SKILL-SHARE-1).

use super::*;
use crate::team_library::Library;
use wenlan_types::team::{TeamAccess, TeamSpaceAccess};

const SKILL_MD: &str =
    "---\nname: ship\ndescription: Ship a change safely\n---\nRun the checks, then ship.\n";

struct Team {
    _dir: tempfile::TempDir,
    settings: PathBuf,
    library: Library,
    owner: Member,
}

fn team() -> Team {
    let dir = tempfile::tempdir().unwrap();
    let settings = dir.path().join(shared_space::SETTINGS_FILE);
    let path = team_path(&settings);
    let owner = team::ensure_owner(&path, "Owner").unwrap();
    let library = Library::new(path, false);
    Team {
        _dir: dir,
        settings,
        library,
        owner,
    }
}

fn held(files: &[(&str, &str)]) -> HeldSkill {
    HeldSkill {
        scope: HeldSkillScope::Every,
        to_all_tools: ToAllTools::SaveAgain,
        files: files
            .iter()
            .map(|(path, text)| (path.to_string(), text.as_bytes().to_vec()))
            .collect(),
    }
}

fn ship() -> HeldSkill {
    held(&[
        ("SKILL.md", SKILL_MD),
        ("notes/checks.md", "- Run the tests.\n"),
    ])
}

impl Team {
    fn space(&self, name: &str, restricted: bool) {
        self.library
            .create_group(&self.owner.id, name, restricted)
            .unwrap();
        ensure_library_masters(&self.settings, name).unwrap();
    }

    fn read_as(&self, member: &Member) -> TeamMemberRules {
        let reader = self.library.reader(&member.id, None).unwrap();
        member_rules(&self.settings, &reader).unwrap()
    }

    fn reader(&self) -> Member {
        team::add_member(&team_path(&self.settings), "Reader", &[])
            .unwrap()
            .0
    }

    fn refusal(&self, space: &str, name: &str, skill: Option<&HeldSkill>) -> SkillRefusal {
        match share_skill(&self.settings, space, name, skill) {
            Err(SkillShareError::Refused { refusal, .. }) => refusal,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }
}

fn skill_names(rules: &TeamMemberRules) -> Vec<(&str, Vec<&str>)> {
    rules
        .skill_scopes
        .iter()
        .map(|scope| {
            (
                scope.space.as_str(),
                scope
                    .skills
                    .iter()
                    .map(|skill| skill.name.as_str())
                    .collect(),
            )
        })
        .collect()
}

/// A shared skill is kept as the owner's locked version, read back by
/// members with its files; sharing the same copy again changes nothing,
/// a new copy is a new version, and stopping makes it gone for members.
#[test]
fn share_round_trip_reaches_members_and_stops() {
    let t = team();
    let member = t.reader();
    assert!(t.read_as(&member).skill_scopes.is_empty());

    let shared = share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
    assert_eq!(shared.outcome, "shared");
    let rules = t.read_as(&member);
    assert_eq!(skill_names(&rules), [(SPACE, vec!["ship"])]);
    assert!(
        rules.scopes.is_empty(),
        "a place with skills and no rules sends no Rules page"
    );
    let skill = &rules.skill_scopes[0].skills[0];
    assert!(is_sha(&skill.revision) && skill.approved_at.is_some());
    let paths: Vec<_> = skill.files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, ["SKILL.md", "notes/checks.md"]);
    assert!(skill.files[0].text.contains("Run the checks, then ship."));

    let again = share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
    assert_eq!(again.outcome, "unchanged");
    assert_eq!(t.read_as(&member).etag, rules.etag);

    let edited = held(&[("SKILL.md", &SKILL_MD.replace("then ship", "then ship it"))]);
    let updated = share_skill(&t.settings, SPACE, "ship", Some(&edited)).unwrap();
    assert_eq!(updated.outcome, "updated");
    let after = t.read_as(&member);
    assert_ne!(after.etag, rules.etag);
    assert_eq!(after.skill_scopes[0].skills[0].files.len(), 1);

    let (_, listed) = host_shared_skills(&t.settings).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].person_digest.as_deref(),
        Some(edited.digest().as_str())
    );

    let stopped = unshare_skill(&t.settings, "ship").unwrap();
    assert_eq!(
        (stopped.space.as_str(), stopped.outcome),
        (SPACE, "stopped")
    );
    assert!(t.read_as(&member).skill_scopes.is_empty());
    assert!(host_shared_skills(&t.settings).unwrap().1.is_empty());
    assert_eq!(
        t.refusal(SPACE, "ship", None),
        SkillRefusal::NotYours,
        "the owner's own copy is read again for each share"
    );
    // Shared again after a stop, on top of the archived version.
    assert_eq!(
        share_skill(&t.settings, SPACE, "ship", Some(&ship()))
            .unwrap()
            .outcome,
        "shared"
    );
}

/// A Space's skills reach a member who may read that Space, and a
/// Space-only member gets only their Space's, never the team-wide ones.
#[test]
fn space_skills_reach_only_its_readers() {
    let t = team();
    t.space("Roadmap", false);
    t.space("Hidden", true);
    share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
    let review = held(&[(
        "SKILL.md",
        "---\nname: review\ndescription: Review a diff\n---\nRead it twice.\n",
    )]);
    share_skill(&t.settings, "Roadmap", "review", Some(&review)).unwrap();
    let secret = held(&[(
        "SKILL.md",
        "---\nname: inner\ndescription: Inner circle\n---\nOnly for them.\n",
    )]);
    share_skill(&t.settings, "Hidden", "inner", Some(&secret)).unwrap();

    let reader = t.reader();
    assert_eq!(
        skill_names(&t.read_as(&reader)),
        [(SPACE, vec!["ship"]), ("Roadmap", vec!["review"])]
    );
    let guest = team::invite_with_key(
        &team_path(&t.settings),
        "Guest",
        &[TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    )
    .unwrap()
    .0;
    assert_eq!(
        skill_names(&t.read_as(&guest)),
        [("Roadmap", vec!["review"])]
    );

    // One place at a time.
    assert_eq!(
        t.refusal("Roadmap", "ship", Some(&ship())),
        SkillRefusal::SharedElsewhere(SPACE.into())
    );
    assert_eq!(
        t.refusal("Nowhere", "ship", Some(&ship())),
        SkillRefusal::NotTeamSpace
    );
}

/// What a team may not receive is refused with the reason, and nothing is
/// written: scripts, `#!` text, key-like lines, extra settings, a skill
/// kept for one tool or one Space, too much text, and unsafe paths.
#[test]
fn a_skill_a_team_may_not_receive_is_refused() {
    let t = team();
    let not = |reason| SkillRefusal::NotShareable(reason);
    let cases: Vec<(HeldSkill, SkillRefusal)> = vec![
        (
            held(&[("SKILL.md", SKILL_MD), ("scripts/run.sh", "echo hi\n")]),
            not(NotShareableReason::Runnable("scripts/run.sh".into())),
        ),
        (
            held(&[("SKILL.md", SKILL_MD), ("notes.md", "#!/bin/sh\necho hi\n")]),
            not(NotShareableReason::Runnable("notes.md".into())),
        ),
        (
            held(&[
                ("SKILL.md", SKILL_MD),
                ("notes.md", "api-key: w79wxza928af410e9c4f36xdpycb01h6\n"),
            ]),
            not(NotShareableReason::LooksLikeKey),
        ),
        (
            held(&[(
                "SKILL.md",
                "---\nname: ship\ndescription: Ship\nallowed-tools: Bash\n---\nShip.\n",
            )]),
            not(NotShareableReason::ExtraSettings(vec![
                "allowed-tools".into()
            ])),
        ),
        (
            held(&[("SKILL.md", SKILL_MD), ("data.json", "{}\n")]),
            not(NotShareableReason::NotText("data.json".into())),
        ),
        (
            held(&[("SKILL.md", SKILL_MD), ("../escape.md", "out\n")]),
            not(NotShareableReason::UnsafePath("../escape.md".into())),
        ),
        (
            held(&[("SKILL.md", SKILL_MD), ("notes.md", "Ship\u{200b} it.\n")]),
            not(NotShareableReason::HiddenText("notes.md".into())),
        ),
        (
            held(&[("SKILL.md", SKILL_MD), ("big.md", &"a".repeat(70 * 1024))]),
            not(NotShareableReason::TooLarge),
        ),
        (
            held(&[("SKILL.md", "Ship it.\n")]),
            not(NotShareableReason::FrontMatter),
        ),
        (
            held(&[("notes.md", "Ship it.\n")]),
            not(NotShareableReason::NoSkillMd),
        ),
        (
            HeldSkill {
                scope: HeldSkillScope::Tools {
                    tools: vec!["claudecode".into()],
                },
                ..ship()
            },
            SkillRefusal::OneTool {
                tools: vec!["Claude Code".into()],
                step: ToAllTools::SaveAgain,
            },
        ),
        (
            HeldSkill {
                scope: HeldSkillScope::Tools {
                    tools: vec!["claudecode".into(), "codexcli".into()],
                },
                to_all_tools: ToAllTools::RulesShare,
                ..ship()
            },
            SkillRefusal::OneTool {
                tools: vec!["Claude Code".into(), "Codex".into()],
                step: ToAllTools::RulesShare,
            },
        ),
        (
            HeldSkill {
                scope: HeldSkillScope::Space {
                    name: "Roadmap".into(),
                },
                ..ship()
            },
            SkillRefusal::OneSpace,
        ),
    ];
    for (skill, expected) in cases {
        let refusal = t.refusal(SPACE, "ship", Some(&skill));
        assert_eq!(refusal, expected);
        let sentence = refusal.sentence("ship", SPACE);
        assert!(!sentence.contains("w79wxza"), "{sentence}");
    }
    assert_eq!(
        t.refusal(SPACE, "../ship", Some(&ship())),
        not(NotShareableReason::BadName)
    );
    let many: Vec<(String, String)> = (0..40)
        .map(|n| (format!("n{n}.md"), "x\n".to_string()))
        .chain([("SKILL.md".to_string(), SKILL_MD.to_string())])
        .collect();
    let many: Vec<(&str, &str)> = many.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    assert_eq!(
        t.refusal(SPACE, "ship", Some(&held(&many))),
        not(NotShareableReason::TooLarge)
    );
    let nothing = t.read_as(&t.reader());
    assert!(
        nothing.skill_scopes.is_empty() && nothing.scopes.is_empty(),
        "nothing was written"
    );
    assert_eq!(
        not(NotShareableReason::UnsafePath("../escape.md".into())).code(),
        "unsafe_path"
    );
    // Each refusal names a step that works without the app.
    let sentence = |step| {
        SkillRefusal::OneTool {
            tools: vec!["Claude Code".into()],
            step,
        }
        .sentence("ship", SPACE)
    };
    assert_eq!(
        sentence(ToAllTools::RulesShare),
        "\"ship\" is kept for Claude Code only, so it is not shared. Run `wenlan rules share` to give it to all your AI tools (it shows what it copies and asks first), then share it."
    );
    assert_eq!(
        sentence(ToAllTools::SaveAgain),
        "\"ship\" is kept for Claude Code only, so it is not shared. Save it again for all your AI tools with `wenlan skills save ship` and no `--tool` (`wenlan skills save --help` says what it needs), then share it."
    );
    assert_eq!(
        sentence(ToAllTools::OwnCopy {
            tools: vec!["Cursor".into()],
            kept_apart: false,
        }),
        "\"ship\" is kept for Claude Code only, so it is not shared. Cursor already has another skill or folder of that name, so `wenlan rules share` passes it over. Remove or rename the one in Cursor's skills folder, run `wenlan rules share`, then share it."
    );
    assert_eq!(
        sentence(ToAllTools::OwnCopy {
            tools: vec!["Cursor".into()],
            kept_apart: true,
        }),
        "\"ship\" is kept for Claude Code only, so it is not shared. Wenlan leaves what Cursor has under that name as it is, so `wenlan rules share` passes it over. Save the copy to share for all your AI tools with `wenlan skills save ship` and no `--tool` (`wenlan skills save --help` says what it needs), then share it."
    );
    assert_eq!(
        sentence(ToAllTools::FinishReview),
        "\"ship\" is kept for Claude Code only, so it is not shared. Finish its interrupted review in `wenlan rules review` first and, if it is still kept for some AI tools only, save it for all of them with `wenlan skills save ship` and no `--tool`, then share it."
    );
}

/// An edit made through Wenlan reaches the team's copy; a skill that is
/// not shared, or a copy that did not change, writes nothing.
#[test]
fn a_person_edit_follows_only_a_shared_skill() {
    let t = team();
    assert_eq!(
        follow_person_edit(&t.settings, "ship", Some(&ship())).unwrap(),
        None
    );
    share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
    assert_eq!(
        follow_person_edit(&t.settings, "ship", Some(&ship())).unwrap(),
        None
    );
    let edited = held(&[("SKILL.md", &SKILL_MD.replace("ship.", "ship today."))]);
    let followed = follow_person_edit(&t.settings, "ship", Some(&edited))
        .unwrap()
        .unwrap();
    assert_eq!(followed.outcome, "updated");
    let rules = t.read_as(&t.reader());
    assert!(rules.skill_scopes[0].skills[0].files[0]
        .text
        .contains("ship today."));
}

/// A member's computer keeps a received skill only when it passes the
/// same checks; a version that is not the owner's own is not sent.
#[test]
fn received_skills_are_checked_and_forged_versions_are_not_sent() {
    let t = team();
    share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
    let rules = t.read_as(&t.reader());
    let mut skill = rules.skill_scopes[0].skills[0].clone();
    assert!(check_received(&skill).is_ok());
    skill.files.push(wenlan_types::team::TeamProjectSkillFile {
        path: "run.sh".into(),
        text: "echo\n".into(),
    });
    assert!(check_received(&skill).is_err());

    // An AI tool's unlocked version on top is not the team's copy.
    let file = team::read_team(&team_path(&t.settings)).unwrap();
    let root = skills_root(&file, &t.settings).unwrap();
    let folder = root.join(SPACE);
    let id = skill_page_id(SPACE, "ship");
    let (head, _) = page_head(&folder, &id).unwrap();
    let head = head.unwrap();
    let mut page = PageFile::new(SKILL_TITLE, &head.page.body);
    page.id = Some(id.clone());
    let meta = metadata(
        &head.page.body,
        Some(head.sha.clone()),
        &t.owner.id,
        version::AuthorKind::Ai,
        &now(),
    );
    version::write_version(&folder, &t.owner.id, &id, &version::render(&page, &meta)).unwrap();
    assert!(t.read_as(&t.reader()).skill_scopes.is_empty());
}

/// A place with shared skills and no rules is not sent as a Rules page, so
/// a member's first offer there is on top of no version and is taken; an
/// offer an older computer sends with an empty base is taken too.
#[test]
fn a_member_offers_rules_where_only_skills_are_shared() {
    let t = team();
    t.space("Roadmap", false);
    share_skill(&t.settings, "Roadmap", "ship", Some(&ship())).unwrap();
    let member = t.reader();
    let rules = t.read_as(&member);
    assert!(rules.scopes.is_empty(), "{:?}", rules.scopes);
    assert_eq!(skill_names(&rules), [("Roadmap", vec!["ship"])]);

    let reader = t.library.reader(&member.id, None).unwrap();
    for (base, markdown) in [
        (None, "- Ship behind a flag.\n"),
        (Some(String::new()), "- Ship behind a flag today.\n"),
    ] {
        let offer = TeamRulesOffer {
            space: "Roadmap".into(),
            base,
            markdown: markdown.into(),
            by_ai_tool: false,
        };
        let receipt = member_offer(&t.settings, &reader, &offer, version::AuthorKind::Person)
            .unwrap_or_else(|error| panic!("offer refused: {error}"));
        assert_eq!(receipt.space, "Roadmap");
    }
}

/// A key-like skill the person holds is refused for what it is, and its
/// text is never repeated.
#[test]
fn a_key_like_held_skill_is_refused_as_such() {
    let SkillShareError::Refused { refusal, message } = key_like_refusal("ship", SPACE) else {
        panic!("expected a refusal");
    };
    assert_eq!(refusal.code(), "looks_like_key");
    assert!(
        message.contains("looks like a password or key"),
        "{message}"
    );
}

// ── UX-SKILL-SHARE-4: a teammate offers a change to a shared skill ─────

mod offer_tests {
    use super::*;
    use offers::*;
    use wenlan_types::team::{
        TeamProjectSkillFile, TeamRulesOfferState, TeamSkillOffer, TeamSkillOfferCode,
    };

    const CHANGED: &str =
        "---\nname: ship\ndescription: Ship a change safely\n---\nRun the checks, tag, then ship.\n";

    fn offer(name: &str, base: &str, files: &[(&str, &str)], ai: bool) -> TeamSkillOffer {
        TeamSkillOffer {
            name: name.into(),
            base: Some(base.into()),
            files: files
                .iter()
                .map(|(path, text)| TeamProjectSkillFile {
                    path: path.to_string(),
                    text: text.to_string(),
                })
                .collect(),
            by_ai_tool: ai,
        }
    }

    fn kind(ai: bool) -> version::AuthorKind {
        if ai {
            version::AuthorKind::Ai
        } else {
            version::AuthorKind::Person
        }
    }

    impl Team {
        fn offer_as(
            &self,
            member: &Member,
            offer: &TeamSkillOffer,
        ) -> Result<wenlan_types::team::TeamSkillOfferReceipt, SkillOfferError> {
            let reader = self.library.reader(&member.id, None).unwrap();
            member_skill_offer(&self.settings, &reader, offer, kind(offer.by_ai_tool))
        }
    }

    fn code(result: Result<impl std::fmt::Debug, SkillOfferError>) -> TeamSkillOfferCode {
        match result {
            Err(SkillOfferError::Refused(refusal)) => refusal.code,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    /// A reader offers; the owner's list says who and what changes; a newer
    /// offer (by their AI tool) replaces it; Accept makes it the team's
    /// copy, which the owner's own later edit does not write over.
    #[test]
    fn ux_skill_share_4_offer_replace_and_accept() {
        let t = team();
        let amy = t.reader();
        share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
        let base = t.read_as(&amy).skill_scopes[0].skills[0].revision.clone();
        let notes = ("notes/checks.md", "- Run the tests.\n");

        let first = t
            .offer_as(
                &amy,
                &offer("ship", &base, &[("SKILL.md", CHANGED), notes], false),
            )
            .unwrap();
        assert_eq!((first.name.as_str(), first.space.as_str()), ("ship", SPACE));
        let again = t
            .offer_as(
                &amy,
                &offer("ship", &base, &[("SKILL.md", CHANGED), notes], false),
            )
            .unwrap();
        assert_eq!(again.id, first.id, "the same offer again is the same one");
        let listed = host_skill_offers(&t.settings).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].author_name.as_deref(), Some("Reader"));
        assert!(!listed[0].by_ai_tool && !listed[0].by_owner && !listed[0].stale);
        assert_eq!(listed[0].changes.len(), 1);
        assert_eq!(listed[0].changes[0].path, "SKILL.md");
        assert!(listed[0].changes[0].after.contains("tag, then ship"));
        assert_eq!(
            t.read_as(&amy).skill_offers[0].state,
            TeamRulesOfferState::Open
        );

        let newer = t
            .offer_as(&amy, &offer("ship", &base, &[("SKILL.md", CHANGED)], true))
            .unwrap();
        let listed = host_skill_offers(&t.settings).unwrap();
        assert_eq!(listed.len(), 1, "the newer offer replaces the earlier one");
        assert_eq!(listed[0].id, newer.id);
        assert!(listed[0].by_ai_tool);
        // Taking a file away shows as a change too.
        assert!(listed[0]
            .changes
            .iter()
            .any(|change| change.path == "notes/checks.md" && change.after.is_empty()));

        let decided = host_decide_skill_offer(&t.settings, &newer.id, true).unwrap();
        assert!(decided.accepted && decided.name == "ship");
        let rules = t.read_as(&amy);
        let skill = &rules.skill_scopes[0].skills[0];
        assert_ne!(skill.revision, base);
        assert_eq!(skill.files.len(), 1);
        assert!(skill.files[0].text.contains("tag, then ship"));
        assert_eq!(rules.skill_offers[0].state, TeamRulesOfferState::Accepted);
        assert!(host_skill_offers(&t.settings).unwrap().is_empty());
        assert!(host_decide_skill_offer(&t.settings, &newer.id, false).is_err());

        // The owner's own edit made from their older copy does not write
        // over the accepted change.
        let edited = held(&[("SKILL.md", &SKILL_MD.replace("then ship", "then ship now"))]);
        assert_eq!(
            follow_person_edit(&t.settings, "ship", Some(&edited)).unwrap(),
            None
        );
        assert!(t.read_as(&amy).skill_scopes[0].skills[0].files[0]
            .text
            .contains("tag, then ship"));
    }

    /// Stale, same copy, a script, a key-like line, a skill the member may
    /// not read and an unknown one are refused, and nothing is written.
    #[test]
    fn ux_skill_share_4_refusals_write_nothing() {
        let t = team();
        t.space("Hidden", true);
        let amy = t.reader();
        share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
        let inner = held(&[(
            "SKILL.md",
            "---\nname: inner\ndescription: Inner circle\n---\nOnly for them.\n",
        )]);
        share_skill(&t.settings, "Hidden", "inner", Some(&inner)).unwrap();
        let base = t.read_as(&amy).skill_scopes[0].skills[0].revision.clone();
        let notes = ("notes/checks.md", "- Run the tests.\n");
        let stale = t.offer_as(
            &amy,
            &offer("ship", &"0".repeat(64), &[("SKILL.md", CHANGED)], false),
        );
        match stale {
            Err(SkillOfferError::Refused(refusal)) => {
                assert_eq!(refusal.code, TeamSkillOfferCode::Stale);
                assert_eq!(refusal.current_revision.as_deref(), Some(base.as_str()));
            }
            other => panic!("{other:?}"),
        }
        let same = t.read_as(&amy).skill_scopes[0].skills[0].files.clone();
        let same: Vec<(&str, &str)> = same
            .iter()
            .map(|file| (file.path.as_str(), file.text.as_str()))
            .collect();
        assert_eq!(
            code(t.offer_as(&amy, &offer("ship", &base, &same, false))),
            TeamSkillOfferCode::SameText
        );
        assert_eq!(
            code(t.offer_as(
                &amy,
                &offer(
                    "ship",
                    &base,
                    &[("SKILL.md", CHANGED), ("run.sh", "echo hi\n")],
                    false
                )
            )),
            TeamSkillOfferCode::RunnableFile
        );
        assert_eq!(
            code(t.offer_as(
                &amy,
                &offer(
                    "ship",
                    &base,
                    &[
                        (
                            "SKILL.md",
                            &format!("{CHANGED}token = ghp_abcdefghijklmnopqrstuvwxyz0123456789\n")
                        ),
                        notes
                    ],
                    false
                )
            )),
            TeamSkillOfferCode::LooksLikeKey
        );
        assert_eq!(
            code(t.offer_as(
                &amy,
                &offer(
                    "ship",
                    &base,
                    &[(
                        "SKILL.md",
                        &CHANGED.replace("description:", "allowed-tools: Bash\ndescription:")
                    )],
                    false
                )
            )),
            TeamSkillOfferCode::ExtraSettings
        );
        assert_eq!(
            code(t.offer_as(
                &amy,
                &offer("inner", &base, &[("SKILL.md", CHANGED)], false)
            )),
            TeamSkillOfferCode::NotFound
        );
        assert_eq!(
            code(t.offer_as(
                &amy,
                &offer("nowhere", &base, &[("SKILL.md", CHANGED)], false)
            )),
            TeamSkillOfferCode::NotFound
        );
        assert!(host_skill_offers(&t.settings).unwrap().is_empty());
        assert!(t.read_as(&amy).skill_offers.is_empty());
    }

    /// Not now sets an offer aside; only its maker takes one back; an
    /// offer on a copy that changed since cannot be accepted.
    #[test]
    fn ux_skill_share_4_not_now_withdraw_and_stale_accept() {
        let t = team();
        let amy = t.reader();
        let bo = t.reader();
        share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
        let base = t.read_as(&amy).skill_scopes[0].skills[0].revision.clone();
        let mine = t
            .offer_as(&amy, &offer("ship", &base, &[("SKILL.md", CHANGED)], false))
            .unwrap();
        host_decide_skill_offer(&t.settings, &mine.id, false).unwrap();
        assert_eq!(
            t.read_as(&amy).skill_offers[0].state,
            TeamRulesOfferState::NotNow
        );
        assert!(host_skill_offers(&t.settings).unwrap().is_empty());

        let theirs = t
            .offer_as(
                &bo,
                &offer(
                    "ship",
                    &base,
                    &[("SKILL.md", &CHANGED.replace("tag", "label"))],
                    false,
                ),
            )
            .unwrap();
        let amy_reader = t.library.reader(&amy.id, None).unwrap();
        assert!(matches!(
            member_withdraw_skill_offer(&t.settings, &amy_reader, &theirs.id),
            Err(SkillOfferError::Refused(_))
        ));
        // The team's copy moves on: the waiting offer is stale and cannot
        // be accepted.
        let edited = held(&[("SKILL.md", &SKILL_MD.replace("then ship", "then ship now"))]);
        share_skill(&t.settings, SPACE, "ship", Some(&edited)).unwrap();
        let listed = host_skill_offers(&t.settings).unwrap();
        assert!(listed[0].stale);
        assert!(host_decide_skill_offer(&t.settings, &theirs.id, true).is_err());
        let bo_reader = t.library.reader(&bo.id, None).unwrap();
        let taken = member_withdraw_skill_offer(&t.settings, &bo_reader, &theirs.id).unwrap();
        assert_eq!(taken.name, "ship");
        assert!(host_skill_offers(&t.settings).unwrap().is_empty());
    }

    /// After the owner accepts a teammate's change, the owner's list says
    /// whose change the team's copy holds, also after the owner's own next
    /// edit; sharing again replaces it only when the owner said yes, and
    /// then the line is gone.
    #[test]
    fn ux_skill_share_4_accepted_change_is_named_and_replaced_only_on_yes() {
        let t = team();
        let amy = t.reader();
        share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
        let shared = |t: &Team| host_shared_skills(&t.settings).unwrap().1;
        assert!(shared(&t)[0].teammate_change.is_none());
        let base = t.read_as(&amy).skill_scopes[0].skills[0].revision.clone();
        let sent = t
            .offer_as(&amy, &offer("ship", &base, &[("SKILL.md", CHANGED)], true))
            .unwrap();
        host_decide_skill_offer(&t.settings, &sent.id, true).unwrap();
        let change = shared(&t)[0].teammate_change.clone().expect("named");
        assert_eq!(change.author_name.as_deref(), Some("Reader"));
        assert!(change.by_ai_tool);
        assert!(!change.accepted_at.is_empty());

        // The owner's next edit leaves the team's copy, and the line, as
        // they were.
        let edited = held(&[("SKILL.md", &SKILL_MD.replace("then ship", "then ship now"))]);
        assert_eq!(
            follow_person_edit(&t.settings, "ship", Some(&edited)).unwrap(),
            None
        );
        assert!(shared(&t)[0].teammate_change.is_some());
        assert_eq!(
            t.refusal(SPACE, "ship", Some(&edited)),
            SkillRefusal::TeammateChange
        );
        assert!(t.read_as(&amy).skill_scopes[0].skills[0].files[0]
            .text
            .contains("tag, then ship"));

        let replaced =
            share_skill_replacing(&t.settings, SPACE, "ship", Some(&edited), true).unwrap();
        assert_eq!(replaced.outcome, "updated");
        assert!(shared(&t)[0].teammate_change.is_none());
        assert!(t.read_as(&amy).skill_scopes[0].skills[0].files[0]
            .text
            .contains("then ship now"));
    }

    /// Sending the same copy again after Not now is a fresh offer the owner
    /// sees; a stale offer on a skill no longer shared lists no files.
    #[test]
    fn ux_skill_share_4_resent_after_not_now_waits_again() {
        let t = team();
        let amy = t.reader();
        share_skill(&t.settings, SPACE, "ship", Some(&ship())).unwrap();
        let base = t.read_as(&amy).skill_scopes[0].skills[0].revision.clone();
        let copy = offer("ship", &base, &[("SKILL.md", CHANGED)], false);
        let first = t.offer_as(&amy, &copy).unwrap();
        host_decide_skill_offer(&t.settings, &first.id, false).unwrap();
        assert!(host_skill_offers(&t.settings).unwrap().is_empty());
        let again = t.offer_as(&amy, &copy).unwrap();
        assert_ne!(again.id, first.id);
        let listed = host_skill_offers(&t.settings).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, again.id);

        unshare_skill(&t.settings, "ship").unwrap();
        let listed = host_skill_offers(&t.settings).unwrap();
        assert!(listed[0].stale && listed[0].not_shared);
        assert!(listed[0].changes.is_empty());
    }
}
