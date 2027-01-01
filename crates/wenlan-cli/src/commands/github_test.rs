// SPDX-License-Identifier: Apache-2.0
use super::*;

fn folder(state: FolderSyncState, problem: Option<FolderSyncProblem>) -> LinkedVaultEntry {
    LinkedVaultEntry {
        path: "/home/alex/journal".into(),
        folder: "journal".into(),
        ai_edits: None,
        linked_at: None,
        kept_pages: None,
        kept_notes: None,
        conflicts: None,
        github: Some(FolderSyncStatus {
            repository: "alex/journal".into(),
            state,
            problem,
            synced_at: Some(1_000),
            kept_both: Vec::new(),
        }),
    }
}

fn signed_in() -> GithubSignInStatus {
    GithubSignInStatus {
        state: GithubSignInState::SignedIn,
        login: Some("alex".into()),
        name: None,
        picture: None,
        code: None,
        open: None,
        expires_in: None,
        check_every: None,
        problem: None,
    }
}

#[test]
fn ux_sign_9_declining_a_retry_says_the_library_is_still_on_its_way() {
    let mut now = wenlan_types::github_folder::LibraryOnGithub {
        suggested: Some("alex/notes".into()),
        create: String::new(),
        allow: String::new(),
        library: None,
        starting: true,
        other_folder: None,
        problem: Some(FolderSyncProblem::KeepsFailing {
            said: "no answer".into(),
        }),
    };
    let expected = "Nothing was changed. Your library is still on its way to \
                    github.com/alex/notes. `wenlan github library --stop` ends that.";
    assert_eq!(library::declined(&now), expected);
    now.problem = None;
    assert_eq!(library::declined(&now), expected);
    now.starting = false;
    assert_eq!(library::declined(&now), "Nothing was connected.");
}

#[test]
fn ux_sign_6_status_says_who_and_how_each_folder_stands() {
    let standing = Standing {
        sign_in: Some(signed_in()),
        folders: vec![folder(FolderSyncState::Synced, None)],
        library: None,
        open: true,
        not_synced: vec![],
        library_coming: None,
    };
    assert_eq!(
        for_a_person(&standing, 1_000 + 180),
        "Signed in to GitHub as alex.\n\n/home/alex/journal and github.com/alex/journal\n  \
         The same on both sides, 3 min ago.\n"
    );
    // An AI tool sees the folders and not who is signed in.
    let for_a_tool = Standing {
        sign_in: None,
        folders: vec![folder(
            FolderSyncState::Stopped,
            Some(FolderSyncProblem::BothChanged {
                files: vec!["plan.md".into()],
            }),
        )],
        library: None,
        open: true,
        not_synced: vec![],
        library_coming: None,
    };
    let text = for_a_person(&for_a_tool, 1_000);
    assert!(!text.contains("Signed in"), "{text}");
    assert!(
        text.contains("Changed here and on GitHub: plan.md."),
        "{text}"
    );
    let mut settled = folder(FolderSyncState::Synced, None);
    if let Some(github) = &mut settled.github {
        github.kept_both = vec!["plan (other version, 2026-12-27).md".into()];
    }
    let text = for_a_person(
        &Standing {
            sign_in: None,
            folders: vec![settled],
            library: None,
            open: true,
            not_synced: vec![],
            library_coming: None,
        },
        1_000,
    );
    assert!(
        text.contains("both versions are there: plan (other version, 2026-12-27).md"),
        "{text}"
    );
    let empty = Standing {
        sign_in: Some(signed_in()),
        folders: vec![],
        library: None,
        open: true,
        not_synced: vec![],
        library_coming: None,
    };
    assert!(for_a_person(&empty, 0).contains("wenlan github connect <folder>"));
    let coming = |problem| library::Coming {
        repository: "alex/notes".into(),
        problem,
        tries_again: false,
    };
    let starting = Standing {
        library_coming: Some(coming(None)),
        ..empty
    };
    let text = for_a_person(&starting, 0);
    assert!(text.ends_with("\nYour library and github.com/alex/notes\n  On its way there.\n"));
    let unanswered = Standing {
        library_coming: Some(library::Coming {
            tries_again: true,
            ..coming(Some(FolderSyncProblem::KeepsFailing {
                said: "no answer".into(),
            }))
        }),
        ..starting
    };
    let text = for_a_person(&unanswered, 0);
    assert!(
        text.contains("Not there yet. GitHub could not be reached. Wenlan tries again by itself.")
    );
    let failed = Standing {
        library_coming: Some(coming(Some(FolderSyncProblem::NotAllowed))),
        ..unanswered
    };
    let text = for_a_person(&failed, 0);
    assert!(text.contains("Not there yet. Wenlan may not use"), "{text}");
    assert!(!text.contains("Nothing is kept"), "{text}");
    let kept = Standing {
        library_coming: None,
        library: folder(FolderSyncState::Synced, None).github,
        ..failed
    };
    let text = for_a_person(&kept, 1_000);
    assert!(
        text.ends_with(
            "\nYour library and github.com/alex/journal\n  The same on both sides, just now.\n"
        ),
        "{text}"
    );
}

#[test]
fn ux_sign_14_the_terminal_says_what_stays_and_what_is_to_come() {
    let one = |kind, name: &str, why| NotSynced {
        kind,
        name: name.into(),
        why,
    };
    let said = left(&[
        one(NotSyncedKind::Picture, "trip.mp4", NotSyncedWhy::TooLarge),
        one(NotSyncedKind::Rules, "shared", NotSyncedWhy::LooksLikeKey),
        one(NotSyncedKind::Rules, "", NotSyncedWhy::NeedsAnswer),
        one(NotSyncedKind::Rules, "", NotSyncedWhy::AllGone),
        one(NotSyncedKind::Rules, "when-travel", NotSyncedWhy::Differs),
    ]);
    assert_eq!(
        said,
        "  Only on this computer: trip.mp4 (over 20 MB), your shared rules (may hold a \
         password or key), the rule travel (your other computer has another version).\n  \
         Not here yet: rules in your library (an edit in an AI tool's rules waits for you: \
         `wenlan rules review`), rules in your library (your rules here are gone, so the \
         library keeps its own).\n"
    );
    assert_eq!(left(&[]), "");
}

/// Names come from a repository others may write to.
#[test]
fn a_file_name_cannot_write_to_the_terminal() {
    let said = why(
        &FolderSyncProblem::BothChanged {
            files: vec!["a\u{1b}[2Jb.md".into(); 5],
        },
        "alex/journal",
    );
    assert!(!said.contains('\u{1b}'), "{said:?}");
    assert!(said.contains("and others"), "{said}");
}

#[test]
fn ux_sign_6_the_question_names_both_places_and_what_is_sent() {
    let new = question("/home/alex/journal", "alex/journal", true);
    for part in [
        "/home/alex/journal",
        "github.com/alex/journal",
        "notes and attachments",
        "AI tools",
        "become pages",
    ] {
        assert!(new.contains(part), "{part}: {new}");
    }
    assert!(!question("/j", "alex/journal", false).contains("become pages"));
}

#[test]
fn a_link_the_settings_spell_another_way_is_found() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("journal")).unwrap();
    let mut link = folder(FolderSyncState::NotYet, None);
    link.path = dir
        .path()
        .join("journal/../journal")
        .to_str()
        .unwrap()
        .into();
    let full = full_path(&dir.path().join("journal")).unwrap();
    let links = [link];
    assert!(entry(&links, &full).is_some());
    assert!(entry(&links, "/elsewhere").is_none());
}

/// Refused before the daemon is asked anything.
#[tokio::test]
async fn ux_sign_6_an_ai_tool_cannot_connect_a_folder() {
    let client = WenlanClient::from_env_with_context(Some("codex"), None).unwrap();
    let here = || std::path::PathBuf::from(".");
    let library = |stop| GithubCommand::Library {
        repository: None,
        stop,
    };
    for (command, starts_something) in [
        (GithubCommand::Connect { folder: here() }, true),
        (GithubCommand::Sync { folder: here() }, false),
        (GithubCommand::Stop { folder: here() }, false),
        (library(false), true),
        (library(true), false),
        (GithubCommand::SignIn, true),
        (GithubCommand::SignOut, false),
    ] {
        let stops = matches!(command, GithubCommand::Library { stop: true, .. });
        let refusal = run(&client, Some(command), ResolvedFormat::Table, false)
            .await
            .unwrap_err()
            .to_string();
        // UX-SIGN-17: the person's terminal would not let them in either.
        let said = if starts_something && !OPEN {
            NOT_OPEN
        } else {
            "only the person can sign in"
        };
        assert!(refusal.starts_with(said), "{refusal}");
        // What the person is asked to run does what was asked for.
        assert_eq!(stops, refusal.contains("`wenlan github library --stop`"));
    }
}

/// What the terminal takes for live is what the daemon takes for it.
#[test]
fn ux_sign_17_the_terminal_and_the_daemon_open_together() {
    let root = tempfile::tempdir().unwrap();
    let account = wenlan_core::account::Account::open(root.path()).unwrap();
    assert_eq!(OPEN, account.status().state != AccountState::Off);
}

#[test]
fn ux_sign_2_status_never_has_the_short_code() {
    let waiting = GithubSignInStatus {
        state: GithubSignInState::Waiting,
        code: Some("ABCD-1234".into()),
        ..signed_in()
    };
    assert_eq!(without_the_code(waiting).code, None);
}

/// UX-SIGN-6: Codex sets the chat it runs in, and no name.
#[test]
fn ux_sign_6_a_command_run_in_an_ai_chat_is_not_the_persons() {
    let session = wenlan_types::sessions::SessionRef::parse("codex:abc").ok();
    assert!(session.is_some());
    let in_a_chat = WenlanClient::for_local_rules_with_identity(None, None)
        .unwrap()
        .with_session(session)
        .unwrap();
    assert!(!in_a_chat.names_an_agent());
    assert!(in_a_chat.runs_for_an_ai_tool());
    let refusal = only_the_person(&in_a_chat, THE_PERSONS, "wenlan github sign-out")
        .unwrap_err()
        .to_string();
    assert!(refusal.contains("running as an AI tool"), "{refusal}");
}

#[test]
fn ux_sign_17_nobody_is_told_to_sign_in_before_accounts_work() {
    let mut standing = Standing {
        sign_in: Some(GithubSignInStatus {
            state: GithubSignInState::SignedOut,
            ..signed_in()
        }),
        folders: vec![],
        library: None,
        library_coming: None,
        not_synced: vec![],
        open: false,
    };
    assert_eq!(
        for_a_person(&standing, 0),
        "Signing in to Wenlan is not open yet. It comes in a later version.\nNothing is kept on GitHub.\n"
    );
    standing.sign_in = None;
    assert_eq!(for_a_person(&standing, 0), "Nothing is kept on GitHub.\n");

    let out = GithubSignInStatus {
        state: GithubSignInState::SignedOut,
        ..signed_in()
    };
    let refused = may_start(&out, AccountState::Off).unwrap_err().to_string();
    assert_eq!(refused, NOT_OPEN);
    may_start(&out, AccountState::SignedOut).unwrap();
    // Who is signed in already goes on, also when GitHub asks again.
    may_start(&signed_in(), AccountState::Off).unwrap();
    let again = "When you sign in again";
    assert!(!signed_out(true, AccountState::Off).contains(again));
    assert!(signed_out(true, AccountState::SignedOut).contains(again));
    assert!(!signed_out(false, AccountState::SignedOut).contains(again));
}
