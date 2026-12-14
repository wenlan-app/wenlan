// SPDX-License-Identifier: Apache-2.0
//! Locking a team rule for safety or permissions: on the team server (the
//! owner or an admin, never a plain member or an AI tool's own key), with
//! the locks carried to members in the Rules manifest, and on the person's
//! own daemon (the team host, or an admin's computer that forwards).

use super::*;
use wenlan_types::team::{team_lock, TeamLockReason, TeamRuleLockRequest, TeamRuleUnlockRequest};

const HEADING: &str = "Never push to main";
const LOCKED_TEXT: &str =
    "- Write the test before the fix.\n\n## Never push to main\n- Open a pull request instead.\n";

/// The team host with [`LOCKED_TEXT`] approved everywhere and
/// `SPACE_TEXT` in Roadmap.
async fn host_with_a_lockable_rule() -> Host {
    let h = host_with_rules().await;
    let change = h.propose(rulesync_team::SPACE, LOCKED_TEXT);
    rules::decide_at(h.settings(), &change, true).unwrap();
    h
}

/// `POST /team/v1/library/rules/locks` as `caller`.
async fn lock_post(
    h: &Host,
    caller: &Caller<'_>,
    space: &str,
    heading: &str,
    reason: &str,
    head: &str,
) -> (StatusCode, serde_json::Value) {
    json_reply(
        offer_post(
            h,
            caller,
            "locks",
            serde_json::json!({ "space": space, "heading": heading, "reason": reason, "head": head, "undo": seen(h, heading) }),
        )
        .await,
    )
    .await
}

/// `POST /team/v1/library/rules/unlock` as `caller`.
async fn unlock_post(
    h: &Host,
    caller: &Caller<'_>,
    space: &str,
    heading: &str,
) -> (StatusCode, serde_json::Value) {
    json_reply(
        offer_post(
            h,
            caller,
            "unlock",
            serde_json::json!({ "space": space, "heading": heading, "undo": seen(h, heading) }),
        )
        .await,
    )
    .await
}

/// The lock on `heading` as the caller saw it just before asking: when it
/// was set, or "" for none. Every lock and unlock names it.
fn seen(h: &Host, heading: &str) -> String {
    let Ok(bytes) = std::fs::read(locks_file(h)) else {
        return String::new();
    };
    let kept: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
    kept["locks"]
        .as_array()
        .and_then(|locks| locks.iter().find(|lock| lock["heading"] == heading))
        .and_then(|lock| lock["at"].as_str())
        .unwrap_or_default()
        .to_string()
}

fn locks_file(h: &Host) -> PathBuf {
    h.settings()
        .with_file_name(rulesync_team::locks::LOCKS_FILE)
}

fn everyone(
    rules: &wenlan_types::team::TeamMemberRules,
) -> &wenlan_types::team::TeamMemberRulesScope {
    rules
        .scopes
        .iter()
        .find(|scope| scope.space == rulesync_team::SPACE)
        .unwrap()
}

/// The owner or an admin locks a rule group on a page they may read; a
/// plain member, an AI tool's own key, a stale browser session and a
/// removed admin are refused. Only an approved heading on the version the
/// person read can be locked. Members get the lock with the page (who, why,
/// when) and a new ETag; a member who may not read the page gets nothing.
/// The lock stays across a text change, refuses a change that takes the
/// rule off, survives a fresh read of its file, and comes off for any
/// governor.
#[tokio::test]
async fn team_rule_lock_on_the_team_server() {
    let h = host_with_a_lockable_rule().await;
    h.create_with("Hidden", true).await.unwrap();
    let hidden = h.propose("Hidden", "## Inner\n- Only the inner circle reads this.\n");
    rules::decide_at(h.settings(), &hidden, true).unwrap();
    let amy = h.teammate("Amy", &[]);
    let bo = h.teammate("Bo", &[]);
    let guest = h.teammate(
        "Guest",
        &[wenlan_types::team::TeamSpaceAccess {
            space: "Roadmap".into(),
            access: TeamAccess::Read,
            id: None,
        }],
    );
    team::set_admin(&h.f.state.team_path, &bo.member.id, true).unwrap();
    let (_, bo_tool) = team::issue_tool_key(&h.f.state.team_path, &bo.member.id, "Cursor").unwrap();
    let before = read_rules(&h, &amy.key).await;
    let head = revision_of(&before, rulesync_team::SPACE);
    assert!(everyone(&before).locked.is_empty());

    // Who asks.
    let (status, refused) = lock_post(
        &h,
        &Caller::Key(&amy.key),
        "everyone",
        HEADING,
        "safety",
        &head,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"], team_lock::NOT_GOVERNOR);
    let (status, refused) = lock_post(
        &h,
        &Caller::Key(&bo_tool),
        "everyone",
        HEADING,
        "safety",
        &head,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    let stale_session = h.f.state.sessions.create(&bo.member.id).unwrap();
    let (status, refused) = lock_post(
        &h,
        &Caller::Session(&stale_session),
        "everyone",
        HEADING,
        "safety",
        &head,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"], team_lock::SIGN_IN_AGAIN);

    // A request that does not say what lock was seen is refused in plain
    // words; an AI tool's own key is refused as before, whatever it sends.
    let bare = serde_json::json!({ "space": "everyone", "heading": HEADING });
    for (path, key, status, sentence) in [
        (
            "locks",
            &bo.key,
            StatusCode::UNPROCESSABLE_ENTITY,
            team_lock::INCOMPLETE,
        ),
        (
            "unlock",
            &bo.key,
            StatusCode::UNPROCESSABLE_ENTITY,
            team_lock::INCOMPLETE,
        ),
        ("unlock", &bo_tool, StatusCode::FORBIDDEN, ""),
    ] {
        let (got, refused) =
            json_reply(offer_post(&h, &Caller::Key(key), path, bare.clone()).await).await;
        assert_eq!(got, status, "{path}: {refused}");
        if !sentence.is_empty() {
            assert_eq!(refused["error"], sentence, "{path}");
        }
    }

    // What is asked: only an approved heading on the version read, for
    // safety or permissions, never a page the admin may not read.
    for (space, heading, reason, seen, status, sentence) in [
        (
            "everyone",
            HEADING,
            "safety",
            "0".repeat(64),
            StatusCode::CONFLICT,
            team_lock::STALE,
        ),
        (
            "everyone",
            "",
            "safety",
            head.clone(),
            StatusCode::UNPROCESSABLE_ENTITY,
            team_lock::NO_HEADING,
        ),
        (
            "everyone",
            "Missing",
            "safety",
            head.clone(),
            StatusCode::UNPROCESSABLE_ENTITY,
            team_lock::NOT_ON_PAGE,
        ),
        (
            "everyone",
            "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "safety",
            head.clone(),
            StatusCode::UNPROCESSABLE_ENTITY,
            team_lock::LOOKS_LIKE_KEY,
        ),
        (
            "Hidden",
            "Inner",
            "safety",
            head.clone(),
            StatusCode::NOT_FOUND,
            team_lock::NO_RULES_THERE,
        ),
        (
            "Missing",
            HEADING,
            "safety",
            head.clone(),
            StatusCode::NOT_FOUND,
            team_lock::NO_RULES_THERE,
        ),
    ] {
        let (got, refused) =
            lock_post(&h, &Caller::Key(&bo.key), space, heading, reason, &seen).await;
        assert_eq!(got, status, "{space} {heading}: {refused}");
        assert_eq!(refused["error"], sentence, "{space} {heading}");
    }
    let (status, refused) = lock_post(
        &h,
        &Caller::Key(&bo.key),
        "everyone",
        HEADING,
        "style",
        &head,
    )
    .await;
    assert!(status.is_client_error(), "{status}: {refused}");
    assert!(!locks_file(&h).exists(), "nothing was locked");

    // The admin locks it, from their own computer's key.
    let (status, locked) = lock_post(
        &h,
        &Caller::Key(&bo.key),
        "everyone",
        HEADING,
        "safety",
        &head,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{locked}");
    assert_eq!(locked["locked"], true);
    assert_eq!(locked["reason"], "safety");
    assert_eq!(locked["note"], team_lock::OLDER_MEMBERS);
    let (status, again) = lock_post(
        &h,
        &Caller::Key(&bo.key),
        "everyone",
        HEADING,
        "safety",
        &head,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["unchanged"], true, "{again}");

    // Members get it with the page, and the ETag moves.
    let after = read_rules(&h, &amy.key).await;
    assert_ne!(after.etag, before.etag);
    let lock = &everyone(&after).locked;
    assert_eq!(lock.len(), 1, "{lock:?}");
    assert_eq!(lock[0].heading, HEADING);
    assert_eq!(lock[0].reason, TeamLockReason::Safety);
    assert_eq!(lock[0].by.as_deref(), Some("Bo"));
    assert!(!lock[0].at.is_empty());
    // A lock never widens what someone reads: the guest gets no team-wide
    // page, so no lock either.
    let guest_rules = read_rules(&h, &guest.key).await;
    assert!(
        guest_rules
            .scopes
            .iter()
            .all(|scope| scope.space != rulesync_team::SPACE && scope.locked.is_empty()),
        "{:?}",
        guest_rules.scopes
    );
    // Locks live in their own file; a fresh read (as after a restart)
    // still has it, recorded as the admin's.
    let kept: serde_json::Value =
        serde_json::from_slice(&std::fs::read(locks_file(&h)).unwrap()).unwrap();
    assert_eq!(kept["locks"][0]["heading"], HEADING, "{kept}");
    assert_eq!(kept["locks"][0]["page"], rulesync_team::SPACE, "{kept}");
    assert_eq!(kept["locks"][0]["by"], bo.member.id.as_str(), "{kept}");
    assert_eq!(
        everyone(&read_rules(&h, &amy.key).await).locked,
        everyone(&after).locked
    );

    // A change that takes the locked rule off is refused, to the admin on
    // the team server and to the owner on the host; nothing is changed.
    let (_, offered) = offer(
        &h,
        &Caller::Key(&amy.key),
        "everyone",
        Some(&head),
        "- Write the test before the fix.\n",
    )
    .await;
    let removal = offered["id"].as_str().unwrap().to_string();
    let (status, refused) = review_decide(&h, &Caller::Key(&bo.key), &removal, true).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"], team_lock::LOCKED_RULE_REMOVED);
    let refused = rules::decide_at(h.settings(), &removal, true).unwrap_err();
    assert!(
        refused
            .to_string()
            .contains("locked rule \"Never push to main\""),
        "{refused}"
    );
    assert_eq!(
        everyone(&read_rules(&h, &amy.key).await).markdown,
        LOCKED_TEXT
    );
    let (status, _) = review_decide(&h, &Caller::Key(&bo.key), &removal, false).await;
    assert_eq!(status, StatusCode::OK);
    // So is one that repeats the heading: no one group would be locked.
    let (_, offered) = offer(
        &h,
        &Caller::Key(&amy.key),
        "everyone",
        Some(&head),
        &format!("{LOCKED_TEXT}\n## Never push to main\n- Unless it is a hotfix.\n"),
    )
    .await;
    let repeat = offered["id"].as_str().unwrap().to_string();
    let (status, refused) = review_decide(&h, &Caller::Key(&bo.key), &repeat, true).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"], team_lock::LOCKED_RULE_REMOVED);
    let (status, _) = review_decide(&h, &Caller::Key(&bo.key), &repeat, false).await;
    assert_eq!(status, StatusCode::OK);
    let (status, code, _) = coded(h.unshare(rulesync_team::SPACE, HEADING).unwrap_err());
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::CONFLICT, "locked_rule_removed")
    );
    assert!(
        rules::proposals_at(h.settings()).unwrap().is_empty(),
        "the refused take-back left no change waiting"
    );
    assert_eq!(
        everyone(&read_rules(&h, &amy.key).await).markdown,
        LOCKED_TEXT
    );

    // A change to the text under the locked heading is accepted, and the
    // lock stays on the new text.
    let changed = LOCKED_TEXT.replace("instead.", "instead, and wait for review.");
    let (_, offered) = offer(
        &h,
        &Caller::Key(&amy.key),
        "everyone",
        Some(&head),
        &changed,
    )
    .await;
    let edit = offered["id"].as_str().unwrap().to_string();
    let (status, decided) = review_decide(&h, &Caller::Key(&bo.key), &edit, true).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    let edited = read_rules(&h, &amy.key).await;
    assert_eq!(everyone(&edited).markdown, changed);
    assert_eq!(everyone(&edited).locked.len(), 1);

    // A damaged locks file is refused, never read as no locks: nothing is
    // locked or accepted, and members get no new Rules until it is fixed.
    let kept = std::fs::read(locks_file(&h)).unwrap();
    std::fs::write(locks_file(&h), b"{ damaged").unwrap();
    let (status, refused) = unlock_post(&h, &Caller::Key(&bo.key), "everyone", HEADING).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"], team_lock::LOCKS_UNREADABLE);
    assert_eq!(
        member_rules(&h, Some(&amy.key), None).await.status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    // A lock whose rule is no longer on the page (an older server took it
    // off) is not sent, and blocks no other change.
    let mut orphaned: serde_json::Value = serde_json::from_slice(&kept).unwrap();
    let mut gone = orphaned["locks"][0].clone();
    gone["heading"] = "Gone rule".into();
    orphaned["locks"].as_array_mut().unwrap().push(gone);
    std::fs::write(locks_file(&h), orphaned.to_string()).unwrap();
    assert_eq!(everyone(&read_rules(&h, &amy.key).await).locked.len(), 1);
    let base = revision_of(&read_rules(&h, &amy.key).await, rulesync_team::SPACE);
    let more = format!("{changed}\n## Review\n- Read the diff twice.\n");
    let (_, offered) = offer(&h, &Caller::Key(&amy.key), "everyone", Some(&base), &more).await;
    let more_id = offered["id"].as_str().unwrap().to_string();
    let (status, decided) = review_decide(&h, &Caller::Key(&bo.key), &more_id, true).await;
    assert_eq!(status, StatusCode::OK, "{decided}");
    let edited = read_rules(&h, &amy.key).await;
    assert!(
        !std::fs::read_to_string(locks_file(&h))
            .unwrap()
            .contains("Gone rule"),
        "the accept dropped the lock whose rule is gone"
    );
    assert_eq!(everyone(&edited).locked.len(), 1);
    // An unlock checks the heading's shape only, so a lock taken before a
    // stricter key-like check still comes off.
    let (status, answer) = unlock_post(
        &h,
        &Caller::Key(&bo.key),
        "everyone",
        "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["unchanged"], true);

    // A file holding the same lock twice (a hand edit): an unlock through
    // the team server is refused, even the owner's; the owner takes every
    // copy off on the computer that hosts the team, never only the first.
    let mut doubled: serde_json::Value =
        serde_json::from_slice(&std::fs::read(locks_file(&h)).unwrap()).unwrap();
    let copy = doubled["locks"][0].clone();
    let set_at = copy["at"].as_str().unwrap().to_string();
    doubled["locks"].as_array_mut().unwrap().push(copy);
    std::fs::write(locks_file(&h), doubled.to_string()).unwrap();
    let (_, owner_key) = team::owner_key(&h.f.state.team_path, "Owner").unwrap();
    let (status, refused) = unlock_post(&h, &Caller::Key(&owner_key), "everyone", HEADING).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"], team_lock::LOCKED_TWICE);
    let unlocked = rulesync_team::locks::host_unlock(
        h.settings(),
        &TeamRuleUnlockRequest {
            team: None,
            space: rulesync_team::SPACE.into(),
            heading: HEADING.into(),
            undo: set_at.clone(),
            copies: vec![set_at.clone(), set_at],
        },
    )
    .unwrap();
    assert!(!unlocked.locked && !unlocked.unchanged, "{unlocked:?}");
    let open = read_rules(&h, &amy.key).await;
    assert!(everyone(&open).locked.is_empty());
    assert!(!std::fs::read_to_string(locks_file(&h))
        .unwrap()
        .contains(HEADING));
    assert_ne!(open.etag, edited.etag);
    let (status, again) = unlock_post(&h, &Caller::Key(&bo.key), "everyone", HEADING).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["unchanged"], true);

    // The owner locks a Space page the admin may not read; the admin
    // cannot take it off. Admin taken back: refused.
    let hidden_head = rules::shared_at(h.settings(), "")
        .unwrap()
        .scopes
        .into_iter()
        .find(|scope| scope.space == "Hidden")
        .and_then(|scope| scope.head)
        .unwrap();
    let (status, locked) = lock_post(
        &h,
        &Caller::Key(&owner_key),
        "Hidden",
        "Inner",
        "permissions",
        &hidden_head,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{locked}");
    let (status, refused) = unlock_post(&h, &Caller::Key(&bo.key), "Hidden", "Inner").await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{refused}");
    team::set_admin(&h.f.state.team_path, &bo.member.id, false).unwrap();
    let (status, _) = unlock_post(&h, &Caller::Key(&bo.key), "everyone", HEADING).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

/// The team host's owner locks and unlocks on their own computer, as the
/// person (the daemon route's core call), with the same checks.
#[tokio::test]
async fn team_rule_lock_by_the_owner_on_the_host() {
    let h = host_with_a_lockable_rule().await;
    let amy = h.teammate("Amy", &[]);
    let head = h.head(rulesync_team::SPACE).unwrap();
    let request = |head: &str| TeamRuleLockRequest {
        team: None,
        space: rulesync_team::SPACE.into(),
        heading: HEADING.into(),
        reason: TeamLockReason::Permissions,
        head: head.into(),
        undo: String::new(),
    };
    let refused = rulesync_team::locks::host_lock(h.settings(), &request("stale")).unwrap_err();
    assert_eq!(refused.to_string(), team_lock::STALE);
    let answer = rulesync_team::locks::host_lock(h.settings(), &request(&head)).unwrap();
    assert!(answer.locked && !answer.unchanged, "{answer:?}");
    let read = read_rules(&h, &amy.key).await;
    let lock = &everyone(&read).locked;
    assert_eq!(lock[0].reason, TeamLockReason::Permissions);
    assert_eq!(lock[0].by.as_deref(), Some("Owner"));
    // UX-RULE-SHARE-8: the owner's own listing (GET /api/team/rules/shared)
    // shows the lock, why and who, on the page it is on.
    let shared = rules::shared_at(h.settings(), "").unwrap();
    assert!(!shared.locks_unreadable);
    let page = |shared: &wenlan_types::team::TeamRulesShared| {
        shared
            .scopes
            .iter()
            .find(|scope| scope.space == rulesync_team::SPACE)
            .unwrap()
            .locked
            .clone()
    };
    let listed = page(&shared);
    assert_eq!(listed.len(), 1, "{listed:?}");
    assert_eq!(listed[0].heading, HEADING);
    assert_eq!(listed[0].reason, TeamLockReason::Permissions);
    assert_eq!(listed[0].by.as_deref(), Some("Owner"));
    let as_json = serde_json::to_value(&shared).unwrap();
    assert_eq!(as_json["scopes"][0]["locked"][0]["reason"], "permissions");
    // A locks file that cannot be read still lists the rules, says so, and
    // claims no lock.
    let locks_file =
        h.f.state
            .team_path
            .with_file_name(rulesync_team::locks::LOCKS_FILE);
    let kept = std::fs::read(&locks_file).unwrap();
    std::fs::write(&locks_file, b"{ not json").unwrap();
    let damaged = rules::shared_at(h.settings(), "").unwrap();
    assert!(damaged.locks_unreadable);
    assert!(page(&damaged).is_empty());
    assert!(!damaged.scopes[0].markdown.is_empty());
    std::fs::write(&locks_file, kept).unwrap();
    // An Undo of a lock someone changed since is refused and changes
    // nothing; an Undo of the lock as it was set goes ahead.
    let unlock = |undo: String| TeamRuleUnlockRequest {
        team: None,
        space: rulesync_team::SPACE.into(),
        heading: HEADING.into(),
        undo,
        copies: Vec::new(),
    };
    let refused =
        rulesync_team::locks::host_unlock(h.settings(), &unlock(String::new())).unwrap_err();
    assert_eq!(refused.to_string(), team_lock::CHANGED_SINCE);
    assert_eq!(page(&rules::shared_at(h.settings(), "").unwrap()).len(), 1);
    assert!(answer.at.is_some(), "{answer:?}");
    let answer =
        rulesync_team::locks::host_unlock(h.settings(), &unlock(answer.at.unwrap())).unwrap();
    assert!(!answer.locked && !answer.unchanged, "{answer:?}");
    assert!(everyone(&read_rules(&h, &amy.key).await).locked.is_empty());
    let shared = rules::shared_at(h.settings(), "").unwrap();
    assert!(page(&shared).is_empty());
    assert!(!serde_json::to_string(&shared)
        .unwrap()
        .contains("\"locked\""));
    // Two admins both saw the rule unlocked. The first locks it for safety;
    // the second's lock for permissions, sent with what they saw, is refused
    // and the first lock stays.
    let seen_unlocked = |reason| TeamRuleLockRequest {
        reason,
        ..request(&head)
    };
    let first =
        rulesync_team::locks::host_lock(h.settings(), &seen_unlocked(TeamLockReason::Safety))
            .unwrap();
    let refused =
        rulesync_team::locks::host_lock(h.settings(), &seen_unlocked(TeamLockReason::Permissions))
            .unwrap_err();
    assert_eq!(refused.to_string(), team_lock::CHANGED_SINCE);
    let kept = page(&rules::shared_at(h.settings(), "").unwrap());
    assert_eq!(kept[0].reason, TeamLockReason::Safety);
    assert_eq!(Some(&kept[0].at), first.at.as_ref());
    let scope = |shared: wenlan_types::team::TeamRulesShared| shared.scopes[0].clone();
    // The same heading locked twice in the list (a hand edit): both copies
    // are listed, a lock and an ordinary unlock are refused, and the owner
    // takes every copy off only with the copies as they are now.
    let mut kept: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&locks_file).unwrap()).unwrap();
    let mut copy = kept["locks"][0].clone();
    copy["at"] = "2026-01-01T00:00:00Z".into();
    kept["locks"].as_array_mut().unwrap().push(copy);
    std::fs::write(&locks_file, kept.to_string()).unwrap();
    let twice = scope(rules::shared_at(h.settings(), "").unwrap());
    let copies: Vec<String> = twice.locked.iter().map(|lock| lock.at.clone()).collect();
    assert_eq!(copies.len(), 2, "{twice:?}");
    let seen_first = first.at.clone().unwrap();
    for refused in [
        rulesync_team::locks::host_lock(h.settings(), &request(&head)),
        rulesync_team::locks::host_unlock(h.settings(), &unlock(seen_first.clone())),
    ] {
        assert_eq!(refused.unwrap_err().to_string(), team_lock::LOCKED_TWICE);
    }
    let all = |copies: Vec<String>| TeamRuleUnlockRequest {
        copies,
        ..unlock(seen_first.clone())
    };
    let refused =
        rulesync_team::locks::host_unlock(h.settings(), &all(vec![seen_first.clone(), "x".into()]))
            .unwrap_err();
    assert_eq!(refused.to_string(), team_lock::CHANGED_SINCE);
    let gone = rulesync_team::locks::host_unlock(h.settings(), &all(copies)).unwrap();
    assert!(!gone.locked && !gone.unchanged, "{gone:?}");
    let after = scope(rules::shared_at(h.settings(), "").unwrap());
    assert!(
        after.locked.is_empty() && after.inactive.is_empty(),
        "{after:?}"
    );
    // Locked again, as seen unlocked, for what follows.
    let again =
        rulesync_team::locks::host_lock(h.settings(), &seen_unlocked(TeamLockReason::Safety))
            .unwrap();
    // With one copy left, the copies the person saw must still be all of
    // them: two seen, one there, is refused.
    let one_left = again.at.clone().unwrap();
    let refused = rulesync_team::locks::host_unlock(
        h.settings(),
        &TeamRuleUnlockRequest {
            copies: vec![seen_first.clone(), one_left.clone()],
            ..unlock(one_left)
        },
    )
    .unwrap_err();
    assert_eq!(refused.to_string(), team_lock::CHANGED_SINCE);
    // A page Markdown reads differently from the rule groups (an underlined
    // heading) would drop its locks at every member: the lock is refused.
    let unclear = format!("{LOCKED_TEXT}\nReviews\n-------\n- Ask a teammate.\n");
    let change = h.propose(rulesync_team::SPACE, &unclear);
    rules::decide_at(h.settings(), &change, true).unwrap();
    let head = h.head(rulesync_team::SPACE).unwrap();
    let refused = rulesync_team::locks::host_lock(h.settings(), &request(&head)).unwrap_err();
    assert_eq!(refused.to_string(), team_lock::PAGE_UNCLEAR);
    // The lock set before the page went unclear is kept but does not hold:
    // the owner's listing says inactive, not locked, and no member gets it.
    let unclear_page = scope(rules::shared_at(h.settings(), "").unwrap());
    assert!(unclear_page.locked.is_empty(), "{unclear_page:?}");
    assert_eq!(unclear_page.inactive.len(), 1, "{unclear_page:?}");
    assert_eq!(unclear_page.inactive[0].heading, HEADING);
    let got = read_rules(&h, &amy.key).await;
    let got = everyone(&got);
    assert!(rulesync_team::locks_in_force(&got.markdown, &got.locked).is_empty());
    // The owner can still take it off, naming the lock they were shown.
    assert_eq!(Some(&unclear_page.inactive[0].at), again.at.as_ref());
    let gone = rulesync_team::locks::host_unlock(h.settings(), &unlock(again.at.unwrap())).unwrap();
    assert!(!gone.locked && !gone.unchanged, "{gone:?}");
    let after = scope(rules::shared_at(h.settings(), "").unwrap());
    assert!(after.inactive.is_empty(), "{after:?}");
}

/// `GET /api/team/rules/received` as the person: what this computer holds.
async fn received_now(app: &crate::router::AppRouter) -> serde_json::Value {
    use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};
    let request = Request::builder()
        .method(Method::GET)
        .uri("/api/team/rules/received")
        .header(CALLER_HEADER, PERSON_CALLER_VALUE)
        .header(PERSON_KEY_HEADER, crate::person_key::test_key())
        .body(Body::empty())
        .unwrap();
    let (status, received) = json_reply(app.clone().oneshot(request).await.unwrap()).await;
    assert_eq!(status, StatusCode::OK, "{received}");
    received
}

/// An admin's own daemon locks and unlocks as the person, through the team
/// server with the member key; an AI tool or a terminal that named one is
/// refused, and so is a computer on no team (a 4xx, never a 500).
#[tokio::test]
async fn team_rule_lock_from_an_admins_daemon() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "team_routes::tests::library_rules::locks::team_rule_lock_from_an_admins_daemon",
        &[],
        scratch.path(),
    ) {
        return;
    }
    let h = host_with_a_lockable_rule().await;
    let bo = h.teammate("Bo", &[]);
    team::set_admin(&h.f.state.team_path, &bo.member.id, true).unwrap();
    let url = listening(&h).await;
    let app = crate::router::build_router(Arc::new(tokio::sync::RwLock::new(
        crate::state::ServerState::default(),
    )));
    let head = revision_of(&read_rules(&h, &bo.key).await, rulesync_team::SPACE);
    let lock = serde_json::json!({
        "space": "everyone", "heading": HEADING, "reason": "safety", "head": head, "undo": "",
    });
    let unlock = serde_json::json!({ "space": "everyone", "heading": HEADING, "undo": "" });

    // A computer on no team.
    for (path, body) in [
        ("/api/team/rules/locks", &lock),
        ("/api/team/rules/unlock", &unlock),
    ] {
        let (status, answer) = local_post(&app, LocalCaller::Person, path, body.clone()).await;
        assert!(status.is_client_error(), "{path} {status}: {answer}");
        assert_eq!(
            answer["error"],
            wenlan_types::team::team_choice::ON_NO_TEAM,
            "{answer}"
        );
        assert_eq!(answer["code"], "on_no_team", "{answer}");
    }

    let settings = wenlan_core::shared_space::settings_path();
    std::fs::create_dir_all(settings.parent().unwrap()).unwrap();
    let me = wenlan_types::team::TeamMe {
        member_id: bo.member.id.clone(),
        name: "Bo".into(),
        spaces: Vec::new(),
        library_spaces: Vec::new(),
        library_access: None,
        app_read_only: None,
        has_write_grant: None,
        team: Some(wenlan_types::team::TeamInfo {
            id: "fixture-team".into(),
            name: Some("Acme".into()),
        }),
        role: wenlan_types::team::TeamRole::Member,
        admin: true,
        signed_in_with: None,
        accounts: Vec::new(),
    };
    wenlan_core::shared_space::remember_membership(&settings, &url, &bo.key, &me).unwrap();

    // An AI tool, or a terminal that named one, is refused here.
    for caller in [LocalCaller::AiTool, LocalCaller::Agent] {
        let (status, answer) =
            local_post(&app, caller, "/api/team/rules/locks", lock.clone()).await;
        assert!(status.is_client_error(), "{caller:?}: {answer}");
        assert_eq!(answer["error"], team_lock::ONLY_THE_PERSON, "{answer}");
    }
    assert!(!locks_file(&h).exists(), "nothing was locked");

    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/locks",
        lock.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["locked"], true);
    assert_eq!(answer["team"], "Acme");
    let kept: serde_json::Value =
        serde_json::from_slice(&std::fs::read(locks_file(&h)).unwrap()).unwrap();
    assert_eq!(kept["locks"][0]["by"], bo.member.id.as_str(), "{kept}");
    // UX-RULE-SHARE-8: this computer read the team's Rules again, so its
    // own listing shows the lock, and the version an admin locks on.
    let received = received_now(&app).await;
    let page = &received["teams"][0]["scopes"][0];
    assert_eq!(page["revision"], head, "{received}");
    assert_eq!(page["locked"][0]["heading"], HEADING, "{received}");
    assert_eq!(page["locked"][0]["by"], "Bo", "{received}");
    // A team not governed from here is not found.
    let mut elsewhere = unlock.clone();
    elsewhere["team"] = "Other".into();
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/unlock",
        elsewhere,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{answer}");

    // An unlock that does not say what lock was seen is refused in plain
    // words; with the lock as this computer received it, it goes ahead.
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/unlock",
        serde_json::json!({ "space": "everyone", "heading": HEADING }),
    )
    .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["error"], team_lock::INCOMPLETE);
    let mut unlock = unlock;
    unlock["undo"] = page["locked"][0]["at"].clone();
    let (status, answer) =
        local_post(&app, LocalCaller::Person, "/api/team/rules/unlock", unlock).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    assert_eq!(answer["locked"], false);
    // The owner locks on the host meanwhile. This computer still shows the
    // rule unlocked, so its lock is refused; it has read the team's rules
    // again by the time it answers, and its listing shows the owner's lock.
    rulesync_team::locks::host_lock(
        h.settings(),
        &TeamRuleLockRequest {
            team: None,
            space: rulesync_team::SPACE.into(),
            heading: HEADING.into(),
            reason: TeamLockReason::Permissions,
            head: head.clone(),
            undo: String::new(),
        },
    )
    .unwrap();
    let (status, answer) = local_post(
        &app,
        LocalCaller::Person,
        "/api/team/rules/locks",
        lock.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"], team_lock::CHANGED_SINCE);
    let received = received_now(&app).await;
    let page = &received["teams"][0]["scopes"][0];
    assert_eq!(page["locked"][0]["reason"], "permissions", "{received}");
    assert_eq!(page["locked"][0]["by"], "Owner", "{received}");
    // The server's refusal reaches the person in Wenlan's own words.
    let (status, answer) = local_post(&app, LocalCaller::Person, "/api/team/rules/locks", {
        let mut stale = lock.clone();
        stale["head"] = "0".repeat(64).into();
        stale
    })
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["error"], team_lock::STALE);
}
