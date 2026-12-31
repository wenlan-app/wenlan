// SPDX-License-Identifier: Apache-2.0
//! The account against a stand-in for its service. What the real service
//! answers is tested beside it (`relay/tests/account-runtime.test.mjs`).

use super::*;
use crate::github_sign_in::github_sign_in_test::{private_data_dir, signed_in, tokens, FakeGithub};
use serde_json::Value;

const SIGN_IN: &str = "POST /v1/sign-in";
const ACCOUNT: &str = "GET /v1/account";
const SESSION: &str = "5e551015e551015e551015e551015e55";

fn known(computers: &[(&str, bool)]) -> Value {
    let computers: Vec<Value> = computers
        .iter()
        .map(|(id, here)| json!({"id": id, "name": id, "here": here, "seen_at": 1}))
        .collect();
    json!({
        "sign_ins": [{"provider": "github", "login": "alex"}],
        "library": "github:alex/wenlan",
        "computers": computers,
    })
}

struct World {
    root: tempfile::TempDir,
    fake: FakeGithub,
    github: Arc<GithubSignIn>,
    account: Arc<Account>,
}

impl World {
    async fn new() -> Self {
        let root = private_data_dir();
        let fake = FakeGithub::start();
        let github = signed_in(&fake, root.path(), 28_800).await;
        let account = Account::at(root.path(), Some(fake.base())).unwrap();
        Self {
            root,
            fake,
            github,
            account,
        }
    }

    /// Signed in, with a second computer in the account.
    async fn signed_in() -> Self {
        let world = Self::new().await;
        let opened = json!({
            "session": SESSION,
            "account": known(&[("laptop", true), ("desktop", false)]),
        });
        world.fake.on(SIGN_IN, vec![(200, opened)]);
        world.account.sign_in(&world.github).await.unwrap();
        world
    }

    fn state(&self) -> AccountState {
        self.account.status().state
    }

    fn file(&self) -> PathBuf {
        self.root.path().join(FILE_NAME)
    }
}

#[tokio::test]
async fn ux_sign_10_signing_in_finds_the_library_and_the_other_computers_also_offline() {
    let world = World::signed_in().await;
    let status = world.account.status();
    assert_eq!(status.state, AccountState::SignedIn);
    assert_eq!(status.library.as_deref(), Some("github:alex/wenlan"));
    assert_eq!(status.computers.len(), 2);
    assert_eq!(world.account.signed_in_as().as_deref(), Some("alex"));

    // The service gets the token, and a name for this computer.
    let sent = &world.fake.seen(SIGN_IN)[0].all;
    let body: Value = serde_json::from_str(sent.split_once("\r\n\r\n").unwrap().1).unwrap();
    assert_eq!(body["provider"], "github");
    assert!(!body["token"].as_str().unwrap().is_empty());
    assert_eq!(body["device_id"].as_str().unwrap().len(), 32);
    assert!(!body["device_name"].as_str().unwrap().is_empty());

    world
        .fake
        .on(ACCOUNT, vec![(503, json!({"error": "away"}))]);
    let away = world.account.refresh().await;
    assert!(matches!(away, Err(AccountError::TryLater(_))), "{away:?}");
    assert_eq!(world.account.status(), status);
    // And after a restart.
    let again = Account::at(world.root.path(), Some(world.fake.base())).unwrap();
    assert_eq!(again.status(), status);
    assert!(!format!("{again:?}").contains(SESSION));
}

#[tokio::test]
async fn ux_sign_10_a_computer_removed_from_another_one_is_signed_out() {
    let world = World::signed_in().await;
    let removed = vec![(401, json!({"error": "removed"}))];
    world.fake.on(ACCOUNT, removed.clone());
    world.fake.on("DELETE /v1/devices/desktop", removed);
    // Every call answers it until all that runs on the sign-in is stopped,
    // also after a restart in between.
    let again = Account::at(world.root.path(), Some(world.fake.base())).unwrap();
    for account in [&world.account, &again] {
        let gone = Err(AccountError::RemovedElsewhere);
        assert_eq!(account.refresh().await, gone);
        assert_eq!(account.remove_computer("desktop").await, gone);
        assert_eq!(account.status().state, AccountState::SignedIn);
    }
    world.account.removed().unwrap();
    assert_eq!(world.state(), AccountState::RemovedElsewhere);
    assert!(!world.file().exists());
    // Signing in again is all it takes.
    world.account.sign_in(&world.github).await.unwrap();
    assert_eq!(world.state(), AccountState::SignedIn);
}

#[tokio::test]
async fn a_session_that_is_only_old_ends_without_a_word_about_removal() {
    let world = World::signed_in().await;
    for (code, error) in [(401, "something_new"), (404, "signed_out")] {
        world
            .fake
            .on(ACCOUNT, vec![(code, json!({ "error": error }))]);
        let unknown = world.account.refresh().await;
        assert!(matches!(unknown, Err(AccountError::TryLater(_))));
        assert_eq!(world.state(), AccountState::SignedIn, "{code} {error}");
    }
    world
        .fake
        .on(ACCOUNT, vec![(401, json!({"error": "signed_out"}))]);
    // Who signed in to GitHub just now is still to be signed in here.
    world.account.sign_in_anew();
    assert_eq!(world.account.refresh().await, Err(AccountError::Ended));
    assert_eq!(world.state(), AccountState::SignedOut);
    assert!(world.account.due_anew().is_some());
    assert!(!world.file().exists());
}

fn shown(world: &World) -> Vec<String> {
    let token = |all: &str| {
        let body = all.split_once("\r\n\r\n").unwrap().1;
        let body: Value = serde_json::from_str(body).unwrap();
        body["token"].as_str().unwrap().to_owned()
    };
    let seen = world.fake.seen(SIGN_IN);
    seen.iter().map(|seen| token(&seen.all)).collect()
}

/// How often GitHub was asked for a new token, once it was asked `times`.
async fn replaced(world: &World, times: usize) -> usize {
    let asked = || {
        let seen = world.fake.seen("POST /token");
        let renewals = seen
            .iter()
            .filter(|seen| seen.all.contains("grant_type=refresh_token"));
        renewals.count()
    };
    for _ in 0..100 {
        if asked() >= times {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    asked()
}

/// The token that was shown is replaced, with nothing else asking for it, and
/// also when the service refused it, the person signed out, or the daemon was
/// stopped in between.
#[tokio::test]
async fn ux_sign_10_the_token_of_a_sign_in_is_replaced_at_once() {
    let world = World::new().await;
    let opened = json!({"session": SESSION, "account": known(&[])});
    let away = json!({"error": "away"});
    world
        .fake
        .on(SIGN_IN, vec![(503, away), (200, opened)])
        .on("POST /token", (2..6).map(|n| tokens(n, 28_800)).collect());
    let first = world.account.sign_in(&world.github).await;
    assert!(matches!(first, Err(AccountError::TryLater(_))), "{first:?}");
    assert_eq!(replaced(&world, 1).await, 1);
    world.account.sign_in(&world.github).await.unwrap();
    assert_eq!(replaced(&world, 2).await, 2);
    let after = world.github.lease().await.unwrap();
    let sent = shown(&world);
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0], sent[1]);
    assert!(!sent.iter().any(|sent| sent == after.token()));

    // Stopped with the token shown and not replaced.
    world.github.will_show(&after).unwrap();
    let before = after.token().to_owned();
    drop(after);
    let github = GithubSignIn::open(world.root.path(), world.fake.urls()).unwrap();
    let after = github.lease().await.unwrap();
    assert_ne!(after.token(), before);
    assert_eq!(replaced(&world, 3).await, 3);

    // Signed out in between, while something still uses the token.
    github.will_show(&after).unwrap();
    github.sign_out().unwrap();
    assert_eq!(replaced(&world, 4).await, 4);
}

/// Only for a while after the person signed in, also when the computer slept.
#[tokio::test]
async fn ux_sign_10_an_older_sign_in_opens_no_session() {
    let world = World::new().await;
    world.account.sign_in_anew();
    assert!(world.account.due_anew().is_some());
    world.account.inner().anew = Some(JustNow::before_a_sleep());
    assert!(world.account.due_anew().is_none());
}

#[tokio::test]
async fn only_another_computer_of_the_person_can_be_removed() {
    let world = World::signed_in().await;
    for wrong in ["laptop", "nobody", "../account"] {
        let answer = world.account.remove_computer(wrong).await;
        assert_eq!(answer, Err(AccountError::NoSuchComputer), "{wrong}");
    }
    let left = known(&[("laptop", true)]);
    world
        .fake
        .on("DELETE /v1/devices/desktop", vec![(200, left)]);
    world.account.remove_computer("desktop").await.unwrap();
    assert_eq!(world.account.status().computers.len(), 1);

    // Removed by another computer a moment before.
    let world = World::signed_in().await;
    let gone = vec![(404, json!({"error": "not_found"}))];
    world.fake.on("DELETE /v1/devices/desktop", gone);
    let left = known(&[("laptop", true)]);
    world.fake.on(ACCOUNT, vec![(200, left)]);
    world.account.remove_computer("desktop").await.unwrap();
    assert_eq!(world.account.status().computers.len(), 1);
}

#[tokio::test]
async fn signing_out_works_offline_and_deleting_does_not_pretend_to() {
    let world = World::signed_in().await;
    // The service does not answer either call.
    let deleted = world.account.delete().await;
    assert!(matches!(deleted, Err(AccountError::TryLater(_))));
    assert_eq!(world.state(), AccountState::SignedIn);
    world.account.sign_out().await.unwrap();
    assert_eq!(world.state(), AccountState::SignedOut);
    assert!(!world.file().exists());
    let mut told = Vec::new();
    for _ in 0..100 {
        told = world.fake.seen("POST /v1/sign-out");
        if !told.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(told[0].all.contains(SESSION));
}

#[tokio::test]
async fn a_sign_in_that_comes_after_the_sign_out_is_not_kept() {
    let world = World::new().await;
    let opened = json!({"session": SESSION, "account": known(&[])});
    world.fake.on(SIGN_IN, vec![(200, opened)]);
    world.fake.slow(Duration::from_millis(400));
    let (signed_in, signed_out) = tokio::join!(world.account.sign_in(&world.github), async {
        tokio::time::sleep(Duration::from_millis(100)).await;
        world.account.sign_out().await
    });
    signed_in.unwrap();
    signed_out.unwrap();
    assert_eq!(world.state(), AccountState::SignedOut);
    assert_eq!(world.fake.seen("POST /v1/sign-out").len(), 1);
}

#[tokio::test]
async fn without_a_service_nothing_is_asked_and_only_one_on_this_computer_can_be_tried() {
    let world = World::new().await;
    let account = Account::at(world.root.path(), None).unwrap();
    assert_eq!(account.status().state, AccountState::Off);
    assert_eq!(
        account.sign_in(&world.github).await,
        Err(AccountError::SignedOut)
    );
    assert!(is_here("http://127.0.0.1:8787"));
    for far in [
        "https://account.example",
        "http://127.0.0.1.example",
        "http://127.0.0.1@example.com",
        "http://localhost.example",
        "x",
    ] {
        assert!(!is_here(far), "{far}");
    }
}
