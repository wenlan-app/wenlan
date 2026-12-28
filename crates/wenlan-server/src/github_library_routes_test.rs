// SPDX-License-Identifier: Apache-2.0
//! Keeping the library on GitHub: the person only, and never beside another
//! way the library already syncs.

use super::*;
use crate::github_folder_routes::github_folder_routes_test::send;
use axum::http::StatusCode;
use serde_json::{json, Value};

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

#[test]
fn ux_sign_9_the_library_is_not_called_synced_while_something_waits() {
    // It began at 10_000 and ended at 11_000.
    let run = |change: &dyn Fn(&mut SharedSyncRun)| {
        let at = |at: i64| {
            chrono::DateTime::from_timestamp_millis(at)
                .unwrap()
                .to_rfc3339()
        };
        let counts = json!({"exported": 1, "applied": 0, "conflicts": 0, "skipped": 0});
        let run = json!({"began": at(10_000), "at": at(11_000), "counts": counts});
        let mut run: SharedSyncRun = serde_json::from_value(run).unwrap();
        change(&mut run);
        run
    };
    let clean = run(&|_| {});
    use FolderSyncState::{Later, NotYet, Synced};
    assert_eq!(with_the_copy(None, None, 11_100), NotYet);
    assert_eq!(with_the_copy(Some(&clean), None, 11_100), Synced);
    assert_eq!(with_the_copy(Some(&clean), Some(9_999), 11_100), Synced);
    // It came from GitHub while the pass was at work, or after it.
    for came in [10_000, 10_500, 11_100] {
        assert_eq!(with_the_copy(Some(&clean), Some(came), 11_100), NotYet);
    }
    let left_for_the_next = run(&|run| run.counts.waiting = 1);
    assert_eq!(
        with_the_copy(Some(&left_for_the_next), None, 11_100),
        NotYet
    );
    assert_eq!(
        with_the_copy(Some(&clean), None, 11_000 + LONG_AGO + 1),
        NotYet
    );
    for stuck in [
        run(&|run| run.paused = Some("the folder is not there".into())),
        run(&|run| run.error = Some("the disk is full".into())),
        run(&|run| run.counts.skipped = 1),
        run(&|run| run.counts.held_back = 30),
    ] {
        assert_eq!(with_the_copy(Some(&stuck), None, 11_100), Later);
    }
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

    let nothing = json!({"create": CREATE, "allow": ALLOW});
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
    let starting = Starting::now();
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
    *ended_with() = worth_saying(&Ok(Some(FolderSyncProblem::HoldsOtherFiles)));
    assert_eq!(problem().await, "holds_other_files");
    let starting = Starting::now();
    assert_eq!(problem().await, Value::Null, "it is being tried again");
    drop(starting);
    stop().unwrap();
    assert_eq!(problem().await, Value::Null);
    *ended_with() = worth_saying(&Err(ServerError::Upstream("no answer".into())));
    assert_eq!(problem().await, "keeps_failing");
    *ended_with() = worth_saying(&Err(ServerError::Internal("disk full".into())));
    assert_eq!(problem().await, "keeps_failing");
    *ended_with() = worth_saying(&Ok(Some(FolderSyncProblem::NotAllowed)));
    assert_eq!(problem().await, Value::Null, "a step the person is taking");
}
