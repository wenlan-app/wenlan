// SPDX-License-Identifier: Apache-2.0
//! Keeping the library on GitHub: the person only, and never beside another
//! way the library already syncs.

use super::*;
use crate::github_folder_routes::github_folder_routes_test::send;
use crate::github_sign_in_routes::github_sign_in_routes_test::{ask, daemon_of};
use crate::person_key::person_key_test::private_data_dir;
use axum::http::StatusCode;
use serde_json::{json, Value};
use wenlan_types::requests::{CALLER_HEADER, PERSON_CALLER_VALUE, PERSON_KEY_HEADER};

const LIBRARY: &str = "/api/library/github";
const SYNC: &str = "/api/library/github/sync";

/// As the settings file would be after the library was shared through it.
fn syncs_through(folder: &Path) {
    let path = settings_path();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let store = json!({"library": {
        "member_id": "alex", "member_name": "Alex", "folder": folder, "device_id": "laptop",
    }});
    std::fs::write(path, store.to_string()).unwrap();
}

#[tokio::test]
async fn ux_sign_2_only_the_person_keeps_the_library_on_github_and_signing_out_stops_it() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_2_only_the_person_keeps_the_library_on_github_and_signing_out_stops_it",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let named = json!({"repository": "alex/wenlan"});
    for (method, path) in [("GET", LIBRARY), ("POST", LIBRARY), ("POST", SYNC)] {
        let (status, _) = send(method, path, named.clone(), Some("claude-code")).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{method} {path}");
    }

    let nothing = json!({"create": create_at(None, None), "allow": ALLOW});
    let (status, answer) = send("GET", LIBRARY, Value::Null, None).await;
    assert_eq!((status, answer), (StatusCode::OK, nothing.clone()));
    // Nobody is signed in here.
    let mut again = nothing.clone();
    again["problem"] = json!({"why": "sign_in_again"});
    for body in [json!({}), named.clone()] {
        let (status, answer) = send("POST", LIBRARY, body, None).await;
        assert_eq!((status, &answer), (StatusCode::OK, &again));
    }
    let (status, _) = send("POST", SYNC, json!({}), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // A folder the person chose, such as one in Google Drive, stays theirs.
    let drive = scratch.path().join("Drive").join("Wenlan");
    syncs_through(&drive);
    let (_, answer) = send("GET", LIBRARY, Value::Null, None).await;
    assert_eq!(answer["other_folder"], json!(drive));
    let (status, answer) = send("POST", LIBRARY, named, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(answer["error"], LIBRARY_SYNCS_ELSEWHERE);
    stop().unwrap();
    assert_eq!(library_folder(), Some(drive));

    let copy = library::folder_for(&wenlan_core::config::data_root(), "alex/wenlan").unwrap();
    syncs_through(&copy);
    let (_, answer) = send("GET", LIBRARY, Value::Null, None).await;
    assert_eq!(
        answer["library"],
        json!({"repository": "alex/wenlan", "state": "not_yet"})
    );
    // An AI tool sees how it stands too, and nothing of who is signed in.
    let (status, seen) = send("GET", "/api/shared", Value::Null, Some("claude-code")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(seen["shares"][0]["github"], answer["library"]);
    // The older routes to it are no way around the person.
    let shared = "/api/library/shared";
    let (status, _) = send("DELETE", shared, Value::Null, Some("claude-code")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let another = library::folder_for(&wenlan_core::config::data_root(), "alex/other").unwrap();
    for folder in [another.clone(), scratch.path().join("anywhere")] {
        let body = json!({"folder": folder});
        let (status, _) = send("POST", "/api/library/shared/sync", body, None).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(library_folder().as_deref(), Some(copy.as_path()));
    }
    // Nobody is signed in, so the look stops, and the library must not write
    // into the copy.
    let (status, answer) = send("POST", SYNC, json!({}), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["library"]["problem"]["why"], "sign_in_again");
    assert!(!copy.exists());

    // A notes folder is never kept in the library's repository.
    let vault = scratch.path().join("journal");
    wenlan_core::config::update_config(|cfg| {
        cfg.linked_vaults
            .push(wenlan_core::linked_vault::LinkedVault {
                path: vault.clone(),
                folder: "journal".into(),
                ai_edits: None,
                linked_at: None,
                github: Some("Alex/Wenlan".into()),
            });
        Ok(())
    })
    .unwrap();
    let look = "/api/linked-vaults/github/sync";
    let (status, answer) = send("POST", look, json!({"path": vault}), None).await;
    assert_eq!(status, StatusCode::OK, "{answer}");
    let problem = &answer["vaults"][0]["github"]["problem"];
    assert_eq!(problem, &json!({"why": "holds_library"}));

    let other = json!({"repository": "alex/other"});
    let (status, _) = send("POST", LIBRARY, other, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let since = STOPS.load(Ordering::SeqCst);
    let (status, _) = send("DELETE", shared, Value::Null, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(library_folder(), None);
    // A pass that began before does not turn it on again.
    let state = SharedState::default();
    library_with(&state, &copy, since).await.unwrap();
    assert_eq!(library_folder(), None);
    assert!(!copy.exists());
    // With nothing kept there, only a first time under way can be stopped.
    let body = json!({"folder": another});
    let (status, _) = send("POST", "/api/library/shared/sync", body, None).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(
        send("DELETE", shared, Value::Null, None).await.0,
        StatusCode::NOT_FOUND
    );
    let starting = Starting::now("alex/other");
    let since = STOPS.load(Ordering::SeqCst);
    let (status, _) = send("DELETE", shared, Value::Null, Some("claude-code")).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    let (status, _) = send("DELETE", shared, Value::Null, None).await;
    assert_eq!(status, StatusCode::OK);
    drop(starting);
    library_with(&state, &copy, since).await.unwrap();
    assert_eq!(library_folder(), None);

    // One that ended without the library there is said once the person looks,
    // and forgotten once they stop.
    let problem =
        || async { send("GET", LIBRARY, Value::Null, None).await.1["problem"]["why"].clone() };
    let ended = |ended: Result<Option<FolderSyncProblem>, ServerError>| {
        Starting::now("alex/other").ended(worth_saying(&ended, By::ThePerson));
    };
    ended(Ok(Some(FolderSyncProblem::NotPrivate)));
    assert_eq!(problem().await, "not_private");
    let starting = Starting::now("alex/other");
    assert_eq!(problem().await, Value::Null, "it is being tried again");
    drop(starting);
    stop().unwrap();
    assert_eq!(problem().await, Value::Null);
    ended(Err(ServerError::Upstream("no answer".into())));
    assert_eq!(problem().await, "keeps_failing");
    ended(Err(ServerError::Internal("disk full".into())));
    assert_eq!(problem().await, "keeps_failing");
    ended(Ok(Some(FolderSyncProblem::NotAllowed)));
    assert_eq!(problem().await, Value::Null, "a step the person is taking");
}

/// Sign in, and say how the library stands once a first time that began with
/// it has ended.
async fn sign_in(state: &SharedState) -> Value {
    for path in ["/api/github/sign-in/start", "/api/github/sign-in/check"] {
        let (status, answer) = ask(state, ("POST", path), true, true, None).await;
        assert_eq!(status, StatusCode::OK, "{answer}");
    }
    while starting() {
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    ask(state, ("GET", LIBRARY), true, true, None).await.1
}

async fn sign_out(state: &SharedState) {
    let sign_out = ("POST", "/api/github/sign-out");
    let (status, _) = ask(state, sign_out, true, true, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(library_folder(), None);
}

#[tokio::test]
async fn ux_sign_9_the_library_comes_back_when_the_same_person_signs_in_again() {
    let scratch = private_data_dir();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_9_the_library_comes_back_when_the_same_person_signs_in_again",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let root = wenlan_core::config::data_root();
    let copy = library::folder_for(&root, "alex/notes").unwrap();
    // This GitHub opens no repository, so one that is tried says so.
    let tried = |answer: &Value| answer["problem"]["why"] == "not_allowed";

    let alex = daemon_of(scratch.path(), "alex").await;
    let answer = sign_in(&alex).await;
    assert_eq!(answer["suggested"], "alex/wenlan");
    assert!(!tried(&answer), "nothing was kept there before: {answer}");
    syncs_through(&copy);
    sign_out(&alex).await;
    // Signed out twice, or the daemon started again, it is still known.
    sign_out(&alex).await;

    let sam = daemon_of(scratch.path(), "sam").await;
    let answer = sign_in(&sam).await;
    assert_eq!(answer["suggested"], "sam/wenlan");
    assert!(!tried(&answer), "someone else's library: {answer}");
    sign_out(&sam).await;

    let alex = daemon_of(scratch.path(), "Alex").await;
    let answer = sign_in(&alex).await;
    assert_eq!(answer["suggested"], "alex/notes");
    assert!(tried(&answer), "{answer}");
    // The page to make it again on has its name.
    let create = "https://github.com/new?name=notes&visibility=private&owner=@me";
    assert_eq!(answer["create"], create);
    // It did not get there, and the person does not want it any more.
    let stop_it = ("DELETE", "/api/library/shared");
    let (status, _) = ask(&alex, stop_it, true, true, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!tried(&sign_in(&alex).await), "stopped before it was back");
    let (status, _) = ask(&alex, stop_it, true, true, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "nothing left to stop");
    sign_out(&alex).await;

    // GitHub did not answer, or Wenlan started again before it was back: it is
    // tried again by itself, but not at once, and not what the person has to
    // settle first.
    let settled = || async {
        while starting() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        ask(&alex, ("GET", LIBRARY), true, true, None).await.1
    };
    let remembered = LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    };
    sign_in(&alex).await;
    remember(Some(remembered.clone()));
    let offline = Err(ServerError::Upstream("no answer".into()));
    let unanswered = Starting::now("alex/notes");
    unanswered.ended(worth_saying(&offline, By::SigningIn));
    unanswered.try_again("alex");
    come_back(&alex).await;
    assert_eq!(
        settled().await["problem"]["why"],
        "keeps_failing",
        "not yet"
    );
    let waiting = settled().await;
    assert_eq!(waiting["starting"], true, "it can be stopped: {waiting}");
    assert_eq!(waiting["suggested"], "alex/notes");
    // The person tries it themselves while GitHub still does not answer.
    let theirs = Starting::now("alex/notes");
    theirs.ended(worth_saying(&offline, By::ThePerson));
    theirs.try_again("alex");
    assert_eq!(settled().await["starting"], true, "it still comes back");
    let due = Instant::now();
    first_time().as_mut().unwrap().again.as_mut().unwrap().at = due;
    come_back(&alex).await;
    assert!(tried(&settled().await), "GitHub answered this time");
    let number = first_time().as_ref().unwrap().number;
    come_back(&alex).await;
    settled().await;
    let same = first_time().as_ref().unwrap().number == number;
    assert!(same, "the person has to allow it first");
    // They set up another repository, which GitHub does not let them use yet:
    // the old one stays away until they sign in again.
    let mut person = HeaderMap::new();
    person.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
    let key = crate::person_key::test_key().parse().unwrap();
    person.insert(PERSON_KEY_HEADER, key);
    let other = serde_json::from_value(json!({"repository": "alex/other"})).unwrap();
    let picked = connect(State(alex.clone()), person.clone(), Json(other)).await;
    let answer = serde_json::to_value(picked.unwrap().0).unwrap();
    assert!(tried(&answer), "{answer}");
    assert!(library_before_at(&settings_path()).unwrap().unwrap().away);
    come_back(&alex).await;
    assert!(!tried(&settled().await), "the old one came back");
    // They pick the old one again themselves, and GitHub is away: it comes back.
    let _ = connect(
        State(alex.clone()),
        person,
        Json(ConnectLibraryRequest {
            repository: Some("alex/notes".into()),
            ..Default::default()
        }),
    )
    .await
    .unwrap();
    assert!(!library_before_at(&settings_path()).unwrap().unwrap().away);
    let old = Starting::now("alex/notes");
    old.ended(worth_saying(&offline, By::ThePerson));
    old.try_again("alex");
    assert_eq!(
        settled().await["starting"],
        true,
        "the old one, picked again"
    );
    sign_out(&alex).await;
    assert!(tried(&sign_in(&alex).await), "signed in again");
    *first_time() = None;
    come_back(&alex).await;
    assert!(tried(&settled().await), "Wenlan started again");
    sign_out(&alex).await;
    come_back(&alex).await;
    assert!(!starting() && !tried(&settled().await), "signed out");
    remember(None);

    // Another folder the person chose meanwhile stays, and stopping it does
    // not bring this one back.
    let drive = scratch.path().join("Drive");
    syncs_through(&drive);
    remember(Some(remembered));
    assert!(!tried(&sign_in(&alex).await));
    assert_eq!(library_folder(), Some(drive));
    for folder in [None, Some(&copy)] {
        if let Some(folder) = folder {
            syncs_through(folder);
        }
        let (status, _) = ask(&alex, stop_it, true, true, None).await;
        assert_eq!(status, StatusCode::OK);
        sign_out(&alex).await;
        let answer = sign_in(&alex).await;
        assert!(!tried(&answer), "the person stopped it: {answer}");
        assert_eq!(answer["suggested"], "Alex/wenlan");
    }

    // What is said is said of the repository that was tried, also while it is
    // under way, and one that holds other files is not suggested again.
    let now = || async { ask(&alex, ("GET", LIBRARY), true, true, None).await.1 };
    let other = Starting::now("alex/other");
    let answer = now().await;
    assert_eq!(answer["suggested"], "alex/other");
    assert_eq!(answer["starting"], true);
    other.ended(Some(FolderSyncProblem::NotPrivate));
    let answer = now().await;
    assert_eq!(answer["suggested"], "alex/other");
    assert_eq!(answer["problem"]["why"], "not_private");
    let other = Starting::now("alex/other");
    other.ended(Some(FolderSyncProblem::HoldsOtherFiles));
    let answer = now().await;
    assert_eq!(answer["suggested"], "Alex/wenlan");
    assert_eq!(answer["problem"], Value::Null);

    // Signed out while it is on its way, and in again before that first time
    // has noticed: it still comes back.
    syncs_through(&copy);
    sign_out(&alex).await;
    let old = Starting::now("alex/notes");
    sign_out(&alex).await;
    assert!(!starting(), "it was stopped");
    let answer = sign_in(&alex).await;
    assert!(tried(&answer), "{answer}");
    old.ended(None);
    drop(old);
    assert!(tried(&now().await), "the old one says nothing any more");
    // An AI tool cannot make Wenlan forget it.
    let (status, _) = ask(&alex, stop_it, false, true, None).await;
    assert_ne!(status, StatusCode::OK);
    assert!(tried(&now().await));

    // This computer was signed out from another one.
    syncs_through(&copy);
    let sign_in_here = alex.read().await.github_sign_in.clone().unwrap();
    crate::github_sign_in_routes::forget(&sign_in_here)
        .await
        .unwrap();
    assert!(!tried(&sign_in(&alex).await));
}

#[tokio::test]
async fn ux_sign_9_the_old_library_stays_away_after_a_restart() {
    let scratch = private_data_dir();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_9_the_old_library_stays_away_after_a_restart",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let alex = daemon_of(scratch.path(), "alex").await;
    sign_in(&alex).await;
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let saved = std::fs::read_to_string(settings_path()).unwrap();
    assert!(!saved.contains("\"away\""));
    assert!(!library_before_at(&settings_path()).unwrap().unwrap().away);

    let mut person = HeaderMap::new();
    person.insert(CALLER_HEADER, PERSON_CALLER_VALUE.parse().unwrap());
    person.insert(
        PERSON_KEY_HEADER,
        crate::person_key::test_key().parse().unwrap(),
    );
    let other = ConnectLibraryRequest {
        repository: Some("alex/other".into()),
        ..Default::default()
    };
    let picked = connect(State(alex.clone()), person, Json(other))
        .await
        .unwrap()
        .0;
    let answer = serde_json::to_value(picked).unwrap();
    assert_eq!(answer["problem"]["why"], "not_allowed");
    assert!(library_before_at(&settings_path()).unwrap().unwrap().away);

    NOT_BY_ITSELF.store(false, Ordering::SeqCst);
    *first_time() = None;
    come_back(&alex).await;
    assert!(library_folder().is_none());
    assert!(!on_its_way() && first_time().is_none());

    assert_eq!(sign_in(&alex).await["problem"]["why"], "not_allowed");
    assert!(!library_before_at(&settings_path()).unwrap().unwrap().away);
}

#[tokio::test]
async fn a_cloud_folder_cancels_a_planned_retry_before_stopping() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::a_cloud_folder_cancels_a_planned_retry_before_stopping",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let starting = Starting::now("alex/notes");
    starting.ended(Some(FolderSyncProblem::KeepsFailing {
        said: "no answer".into(),
    }));
    starting.try_again("alex");
    assert!(on_its_way());

    syncs_through(&scratch.path().join("Drive"));
    assert!(!on_its_way());
    assert!(first_time().as_ref().unwrap().again.is_none());
    assert!(!on_or_starting());
    // Without person headers the GitHub branch refuses, but a cloud folder
    // can be stopped through the normal shared-folder branch.
    let _ = crate::spaces_routes::handle_library_shared_leave(HeaderMap::new())
        .await
        .unwrap();
    assert!(library_folder().is_none());
    assert!(!on_its_way());
}

#[tokio::test]
async fn an_unreachable_github_plans_a_retry_through_start() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::an_unreachable_github_plans_a_retry_through_start",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let alex = daemon_of(scratch.path(), "alex").await;
    sign_in(&alex).await;
    let urls = wenlan_core::github_sign_in::GithubUrls {
        device_code: "http://127.0.0.1:0/device".into(),
        token: "http://127.0.0.1:0/token".into(),
        pictures: "http://127.0.0.1:0/pictures/".into(),
        api: "http://127.0.0.1:0".into(),
    };
    let offline = wenlan_core::github_sign_in::GithubSignIn::open(scratch.path(), urls).unwrap();
    assert_eq!(offline.status().login.as_deref(), Some("alex"));
    alex.write().await.github_sign_in = Some(offline);
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let ended = start(
        &alex,
        "alex/notes".into(),
        By::SigningIn,
        STOPS.load(Ordering::SeqCst),
        false,
    )
    .await
    .unwrap();
    assert!(matches!(ended, Err(ServerError::Upstream(_))));
    assert!(on_its_way());
    assert!(first_time().as_ref().unwrap().again.is_some());
}

#[tokio::test]
async fn ux_sign_9_one_that_waits_can_be_stopped_and_another_repository_waits_for_that() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_9_one_that_waits_can_be_stopped_and_another_repository_waits_for_that",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let alex = daemon_of(scratch.path(), "alex").await;
    sign_in(&alex).await;
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let begin = || {
        start(
            &alex,
            "alex/notes".into(),
            By::SigningIn,
            STOPS.load(Ordering::SeqCst),
            false,
        )
    };
    // This GitHub opens no repository, so one that is looked at says so.
    let looked = |ended: Result<Option<FolderSyncProblem>, ServerError>| ended.unwrap().is_some();
    assert!(looked(begin().await.unwrap()));

    let folders = turn().await;
    let waits = begin();
    stop().unwrap();
    drop(folders);
    assert!(!looked(waits.await.unwrap()), "stopped");

    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let folders = turn().await;
    let waits = begin();
    assert!(not_beside_another("Alex/Notes").is_ok(), "the same one");
    let refused = not_beside_another("alex/other").unwrap_err().to_string();
    assert!(refused.contains("github.com/alex/notes. Stop that first"));
    drop(folders);
    assert!(looked(waits.await.unwrap()), "it goes on");
    let remembered = || library_before_at(&settings_path()).unwrap().is_some();
    first_time().as_mut().unwrap().again = Some(Again::after(0));
    assert!(not_beside_another("alex/other").is_err() && remembered());

    stop().unwrap();
    assert!(not_beside_another("alex/other").is_ok() && !remembered());

    // Even when the remembered repository could not be forgotten, a stop
    // holds until the person signs in again.
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let lock = settings_path().with_extension("lock");
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir(&lock).unwrap();
    stop().unwrap();
    assert!(remembered(), "forgetting failed");
    std::fs::remove_dir(&lock).unwrap();
    come_back(&alex).await;
    assert!(!on_its_way() && first_time().is_none(), "stopped");
    assert_eq!(sign_in(&alex).await["problem"]["why"], "not_allowed");
}

#[tokio::test]
async fn ux_sign_9_waiting_for_a_folder_does_not_connect_another_persons_library() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_9_waiting_for_a_folder_does_not_connect_another_persons_library",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let alex_root = scratch.path().join("alex");
    let sam_root = scratch.path().join("sam");
    std::fs::create_dir_all(&alex_root).unwrap();
    std::fs::create_dir_all(&sam_root).unwrap();
    let alex = daemon_of(&alex_root, "alex").await;
    let sam = daemon_of(&sam_root, "sam").await;
    sign_in(&alex).await;
    sign_in(&sam).await;
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));

    let folders = turn().await;
    let waits = start(
        &alex,
        "alex/notes".into(),
        By::SigningIn,
        STOPS.load(Ordering::SeqCst),
        false,
    );
    tokio::task::yield_now().await;
    let sam_sign_in = sam.read().await.github_sign_in.clone();
    alex.write().await.github_sign_in = sam_sign_in;
    drop(folders);
    assert!(waits.await.unwrap().unwrap().is_none());
    assert!(first_time().is_none(), "nothing said or planned again");
    assert!(library_folder().is_none());
}

#[tokio::test]
async fn ux_sign_9_manual_start_waiting_for_a_folder_does_not_connect_another_persons_library() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_9_manual_start_waiting_for_a_folder_does_not_connect_another_persons_library",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    let alex_root = scratch.path().join("alex");
    let sam_root = scratch.path().join("sam");
    std::fs::create_dir_all(&alex_root).unwrap();
    std::fs::create_dir_all(&sam_root).unwrap();
    let alex = daemon_of(&alex_root, "alex").await;
    let sam = daemon_of(&sam_root, "sam").await;
    sign_in(&alex).await;
    sign_in(&sam).await;
    let alex_sign_in = alex.read().await.github_sign_in.clone();
    let sam_sign_in = sam.read().await.github_sign_in.clone();

    for replacement in [sam_sign_in, None] {
        alex.write().await.github_sign_in = alex_sign_in.clone();
        let folders = turn().await;
        let waits = start(
            &alex,
            "alex/notes".into(),
            By::ThePerson,
            STOPS.load(Ordering::SeqCst),
            false,
        );
        tokio::task::yield_now().await;
        alex.write().await.github_sign_in = replacement;
        drop(folders);
        assert!(waits.await.unwrap().unwrap().is_none());
        assert!(first_time().is_none(), "nothing said or planned again");
        assert!(library_folder().is_none());
    }
}

#[test]
fn ux_sign_9_no_retry_after_a_failed_read_or_for_another_persons_library() {
    let scratch = tempfile::tempdir().unwrap();
    if !crate::person_key::person_key_test::in_isolated_child(
        "github_library_routes::github_library_routes_test::ux_sign_9_no_retry_after_a_failed_read_or_for_another_persons_library",
        &[("WENLAN_NO_AUTOSTART", "1")],
        scratch.path(),
    ) {
        return;
    }
    remember(Some(LibraryBefore {
        login: "alex".into(),
        repository: "alex/notes".into(),
        away: false,
    }));
    let offline = Err(ServerError::Upstream("no answer".into()));
    let picked = Starting::now("Alex/Notes");
    picked.ended(worth_saying(&offline, By::ThePerson));
    picked.try_again("sam");
    assert!(!on_its_way());

    std::fs::write(settings_path(), "{").unwrap();
    assert!(library_before_at(&settings_path()).is_err());
    picked.try_again("alex");
    assert!(!on_its_way());
}

#[test]
fn only_the_persons_own_connecting_starts_from_what_github_has_now() {
    let gone = FolderSyncProblem::ManyGone {
        count: 30,
        on_github: true,
    };
    for problem in [FolderSyncProblem::TakenBackOnGithub, gone] {
        let pass = Pass::Stopped(problem.clone());
        assert!(starts_anew(&pass, By::ThePerson));
        assert!(!starts_anew(&pass, By::SigningIn), "{problem:?}");
        // Then Settings and `wenlan github` say why it is not back.
        let said = worth_saying(&Ok(Some(problem.clone())), By::SigningIn);
        assert_eq!(said, Some(problem));
    }
    let other = Pass::Stopped(FolderSyncProblem::NotAllowed);
    assert!(!starts_anew(&other, By::ThePerson));
}

#[test]
fn the_page_to_make_a_repository_on_has_its_name() {
    let of = |repository, login| create_at(Some(repository), Some(login));
    let mine = "https://github.com/new?name=notes&visibility=private&owner=@me";
    assert_eq!(of("alex/notes", "Alex"), mine);
    assert!(of("garden-club/notes", "alex").ends_with("&owner=garden-club"));
}

#[test]
fn the_tries_to_bring_the_library_back_grow_apart() {
    let minutes = |tries| (Again::after(tries).at - Instant::now()).as_secs_f64() / 60.0;
    let waits: Vec<_> = (0..6).map(|tries| minutes(tries).round()).collect();
    assert_eq!(waits, [1.0, 2.0, 4.0, 8.0, 8.0, 8.0]);
}
