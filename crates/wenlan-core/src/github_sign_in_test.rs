// SPDX-License-Identifier: Apache-2.0
//! The GitHub sign-in against a local stand-in for GitHub, whose answers are
//! the ones the real service gave in the trial of 2026-12-27.

use super::*;
use serde_json::{json, Value};
use std::collections::{HashMap, VecDeque};
use std::io::{Read as _, Write as _};
use std::net::TcpListener;

/// One request the stand-in got: `POST /token` and its headers and body.
#[derive(Clone, Debug)]
pub(crate) struct Seen {
    pub line: String,
    pub all: String,
}

#[derive(Default)]
struct Script {
    answers: HashMap<String, VecDeque<(u16, Value)>>,
    seen: Vec<Seen>,
    slow: Duration,
}

/// A stand-in for GitHub. Each address answers what it was told, in order;
/// the last answer stays.
#[derive(Clone)]
pub(crate) struct FakeGithub {
    base: String,
    script: Arc<Mutex<Script>>,
}

impl FakeGithub {
    pub(crate) fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let script = Arc::new(Mutex::new(Script::default()));
        let held = Arc::downgrade(&script);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let Some(script) = held.upgrade() else { return };
                std::thread::spawn(move || answer(stream, &script));
            }
        });
        Self { base, script }
    }

    pub(crate) fn base(&self) -> String {
        self.base.clone()
    }

    pub(crate) fn urls(&self) -> GithubUrls {
        GithubUrls {
            device_code: format!("{}/device", self.base),
            token: format!("{}/token", self.base),
            api: format!("{}/api", self.base),
            pictures: format!("{}/pictures/", self.base),
        }
    }

    /// `at` is `POST /token`; the answers come in this order.
    pub(crate) fn on(&self, at: &str, answers: Vec<(u16, Value)>) -> &Self {
        let mut script = self.script.lock().unwrap();
        script.answers.insert(at.into(), answers.into());
        self
    }

    pub(crate) fn seen(&self, line: &str) -> Vec<Seen> {
        let script = self.script.lock().unwrap();
        script
            .seen
            .iter()
            .filter(|seen| seen.line == line)
            .cloned()
            .collect()
    }

    pub(crate) fn slow(&self, by: Duration) {
        self.script.lock().unwrap().slow = by;
    }
}

fn answer(mut stream: std::net::TcpStream, script: &Mutex<Script>) {
    let mut bytes = Vec::new();
    let mut chunk = [0u8; 4096];
    let text = loop {
        let Ok(read) = stream.read(&mut chunk) else {
            return;
        };
        bytes.extend_from_slice(&chunk[..read]);
        let text = String::from_utf8_lossy(&bytes).into_owned();
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse().ok())?
                })
                .unwrap_or(0usize);
            if body.len() >= length {
                break text;
            }
        }
        if read == 0 {
            return;
        }
    };
    let line = text.split(' ').take(2).collect::<Vec<_>>().join(" ");
    let ((status, body), slow) = {
        let mut script = script.lock().unwrap();
        script.seen.push(Seen {
            line: line.clone(),
            all: text,
        });
        let slow = script.slow;
        let answers = script.answers.get_mut(&line);
        let next = match answers {
            Some(answers) if answers.len() > 1 => answers.pop_front().unwrap(),
            Some(answers) => answers.front().cloned().unwrap_or((500, json!({}))),
            None => (404, json!({"message": "Not Found"})),
        };
        (next, slow)
    };
    std::thread::sleep(slow);
    // `{"kind": …, "bytes": …}` stands for a file of that kind.
    let (kind, body) = match (body["kind"].as_str(), body["bytes"].as_str()) {
        (Some(kind), Some(bytes)) => (kind.to_owned(), bytes.to_owned()),
        _ => ("application/json".to_owned(), body.to_string()),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: {kind}\r\nlocation: http://127.0.0.1:9/\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
}

/// The tokens GitHub gives, numbered so a test can tell them apart.
pub(crate) fn tokens(number: u32, access_lasts: i64) -> (u16, Value) {
    (
        200,
        json!({
            "access_token": format!("ghu_access{number}"),
            "expires_in": access_lasts,
            "refresh_token": format!("ghr_refresh{number}"),
            "refresh_token_expires_in": 15_724_800,
            "token_type": "bearer",
            "scope": "",
        }),
    )
}

fn refused(error: &str) -> (u16, Value) {
    (200, json!({"error": error, "error_description": "..."}))
}

fn code(lasts: u64) -> (u16, Value) {
    (
        200,
        json!({
            "device_code": "device-secret",
            "user_code": "WDJB-MJHT",
            "verification_uri": "https://evil.example/login",
            "expires_in": lasts,
            "interval": 0,
        }),
    )
}

/// A stand-in that gives a code and then these answers for the tokens.
fn github(tokens: Vec<(u16, Value)>) -> FakeGithub {
    let fake = FakeGithub::start();
    fake.on("POST /device", vec![code(900)])
        .on("POST /token", tokens)
        .on("GET /api/user", vec![(200, json!({"login": "alex"}))]);
    fake
}

/// Signed in as `alex`, with a first access token that lasts this long.
pub(crate) async fn signed_in(
    fake: &FakeGithub,
    root: &Path,
    access_lasts: i64,
) -> Arc<GithubSignIn> {
    fake.on("POST /device", vec![code(900)])
        .on("POST /token", vec![tokens(1, access_lasts)])
        .on("GET /api/user", vec![(200, json!({"login": "alex"}))]);
    let sign_in = GithubSignIn::open(root, fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.state, GithubSignInState::SignedIn);
    sign_in
}

#[tokio::test]
async fn ux_sign_1_a_short_code_becomes_a_sign_in() {
    let fake = github(vec![refused("authorization_pending"), tokens(1, 28_800)]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    assert_eq!(sign_in.status().state, GithubSignInState::SignedOut);

    let status = sign_in.start().await.unwrap();
    assert_eq!(status.state, GithubSignInState::Waiting);
    assert_eq!(status.code.as_deref(), Some("WDJB-MJHT"));
    // GitHub's own page, whatever the answer named.
    assert_eq!(status.open.as_deref(), Some(CODE_PAGE));
    // The code only the daemon keeps is in no answer.
    assert!(!serde_json::to_string(&status)
        .unwrap()
        .contains("device-secret"));

    let status = sign_in.check().await.unwrap();
    assert_eq!(status.state, GithubSignInState::Waiting);
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.state, GithubSignInState::SignedIn);
    assert_eq!(status.login.as_deref(), Some("alex"));
    let answer = serde_json::to_string(&status).unwrap();
    assert!(!answer.contains("ghu_") && !answer.contains("ghr_"));
    assert!(!format!("{sign_in:?}").contains("ghu_"), "hidden from logs");

    // Kept across a restart.
    let again = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    assert_eq!(again.status().login.as_deref(), Some("alex"));
    assert_eq!(again.lease().await.unwrap().token(), "ghu_access1");
}

#[tokio::test]
async fn ux_sign_8_the_name_and_picture_come_with_the_sign_in() {
    let signs_in = |user: Value, picture: (u16, Value)| async move {
        let fake = github(vec![tokens(1, 28_800)]);
        let mut user = user;
        if let Some(at) = user["avatar_url"].as_str() {
            user["avatar_url"] = json!(at.replace("PICTURES/", &fake.urls().pictures));
        }
        fake.on("GET /api/user", vec![(200, user)])
            .on("GET /pictures/7?v=4&s=96", vec![picture]);
        let dir = tempfile::tempdir().unwrap();
        let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
        sign_in.start().await.unwrap();
        let status = sign_in.check().await.unwrap();
        assert_eq!(status.state, GithubSignInState::SignedIn);
        let again = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
        assert_eq!(again.status(), status, "kept across a restart");
        sign_in.sign_out().unwrap();
        assert_eq!(sign_in.status().picture, None);
        (status, fake)
    };
    let alex = json!({"login": "alex", "name": " Alex Doe ", "avatar_url": "PICTURES/7?v=4"});
    let picture = |kind: &str, bytes: &str| (200, json!({"kind": kind, "bytes": bytes}));

    let (status, fake) = signs_in(alex.clone(), picture("image/png", "small")).await;
    assert_eq!(status.name.as_deref(), Some("Alex Doe"));
    assert_eq!(
        status.picture.as_deref(),
        Some("data:image/png;base64,c21hbGw=")
    );
    // The token goes to no one but GitHub's API.
    let asked = fake.seen("GET /pictures/7?v=4&s=96");
    assert!(asked.len() == 1 && !asked[0].all.contains("ghu_"));

    // Without a usable picture the person is signed in all the same.
    let elsewhere = json!({"login": "alex", "avatar_url": "https://evil.example/7?v=4"});
    for (user, answer) in [
        (alex.clone(), picture("image/svg+xml", "<svg/>")),
        (alex.clone(), picture("image/png", &"x".repeat(200_000))),
        (alex, (404, json!({"kind": "image/png", "bytes": "none"}))),
        (elsewhere, picture("image/png", "small")),
    ] {
        assert_eq!(signs_in(user, answer).await.0.picture, None);
    }
}

#[tokio::test]
async fn ux_sign_1_a_code_not_used_says_why() {
    for (error, problem) in [
        ("expired_token", GithubSignInProblem::CodeExpired),
        ("access_denied", GithubSignInProblem::Declined),
        ("incorrect_device_code", GithubSignInProblem::Refused),
    ] {
        let fake = github(vec![refused(error)]);
        let dir = tempfile::tempdir().unwrap();
        let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
        sign_in.start().await.unwrap();
        let status = sign_in.check().await.unwrap();
        assert_eq!(status.state, GithubSignInState::SignedOut);
        assert_eq!(status.problem, Some(problem));
        assert!(!dir.path().join(FILE_NAME).exists());
        // Asking for a new one starts clean.
        assert_eq!(sign_in.start().await.unwrap().problem, None);
    }
    // One that ran out here is not asked about again.
    let fake = github(vec![tokens(1, 28_800)]);
    fake.on("POST /device", vec![code(0)]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.problem, Some(GithubSignInProblem::CodeExpired));
    assert!(fake.seen("POST /token").is_empty());
}

#[tokio::test]
async fn the_code_is_not_asked_about_more_often_than_github_allows() {
    let fake = github(vec![refused("slow_down"), tokens(1, 28_800)]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.check_every, Some(5), "slower after slow_down");
    sign_in.check().await.unwrap();
    assert_eq!(fake.seen("POST /token").len(), 1);
}

#[tokio::test]
async fn a_name_that_did_not_arrive_does_not_lose_the_tokens() {
    let fake = github(vec![tokens(1, 28_800), refused("incorrect_device_code")]);
    fake.on(
        "GET /api/user",
        vec![(502, json!({})), (200, json!({"login": "alex"}))],
    );
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.state, GithubSignInState::Waiting);
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.state, GithubSignInState::SignedIn);
}

#[tokio::test]
async fn signing_out_wins_over_a_check_on_its_way() {
    let fake = github(vec![tokens(1, 28_800)]);
    fake.slow(Duration::from_millis(300));
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    let checking = tokio::spawn({
        let sign_in = sign_in.clone();
        async move { sign_in.check().await }
    });
    while fake.seen("POST /token").is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sign_in.sign_out().unwrap();
    let status = checking.await.unwrap().unwrap();
    assert_eq!(status.state, GithubSignInState::SignedOut);
    assert!(!dir.path().join(FILE_NAME).exists());
}

#[tokio::test]
async fn only_the_code_asked_for_last_counts() {
    let fake = github(vec![tokens(1, 28_800), refused("authorization_pending")]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    // Signed out before the code came: it is not waited for.
    fake.slow(Duration::from_millis(300));
    let starting = tokio::spawn({
        let sign_in = sign_in.clone();
        async move { sign_in.start().await }
    });
    while fake.seen("POST /device").is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sign_in.sign_out().unwrap();
    let status = starting.await.unwrap().unwrap();
    assert_eq!(status.state, GithubSignInState::SignedOut);
    // A new code while the old one is asked about: its answer does not end
    // the wait for the new one.
    sign_in.start().await.unwrap();
    let checking = tokio::spawn({
        let sign_in = sign_in.clone();
        async move { sign_in.check().await }
    });
    while fake.seen("POST /token").is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sign_in.start().await.unwrap();
    checking.await.unwrap().unwrap();
    assert_eq!(sign_in.status().state, GithubSignInState::Waiting);
    assert!(!dir.path().join(FILE_NAME).exists());
}

#[tokio::test]
async fn an_older_code_that_comes_late_does_not_replace_a_newer_one() {
    let fake = github(vec![]);
    let code = |user: &str| {
        (
            200,
            json!({"device_code": "d", "user_code": user, "expires_in": 900, "interval": 0}),
        )
    };
    fake.on("POST /device", vec![code("OLD"), code("NEW")]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    fake.slow(Duration::from_millis(400));
    let older = tokio::spawn({
        let sign_in = sign_in.clone();
        async move { sign_in.start().await }
    });
    while fake.seen("POST /device").is_empty() {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    fake.slow(Duration::ZERO);
    let newer = sign_in.start().await.unwrap();
    assert_eq!(newer.code.as_deref(), Some("NEW"));
    let older = older.await.unwrap().unwrap();
    assert_eq!(older.code.as_deref(), Some("NEW"));
}

#[tokio::test]
async fn a_caller_that_hangs_up_does_not_lose_the_tokens() {
    let fake = github(vec![tokens(1, 60), tokens(2, 28_800)]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    fake.slow(Duration::from_millis(200));
    let short = Duration::from_millis(50);
    assert!(tokio::time::timeout(short, sign_in.check()).await.is_err());
    while sign_in.status().state == GithubSignInState::Waiting {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let kept = || std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
    assert!(kept().contains("ghr_refresh1"));
    assert!(tokio::time::timeout(short, sign_in.lease()).await.is_err());
    // The renewal goes on; the next caller gets what it brought.
    assert_eq!(sign_in.lease().await.unwrap().token(), "ghu_access2");
    assert!(kept().contains("ghr_refresh2"));
}

#[tokio::test]
async fn a_renewal_that_could_not_be_saved_is_saved_before_it_is_used() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    std::fs::create_dir(&root).unwrap();
    let sign_in = signed_in(&fake, &root, 60).await;
    fake.on("POST /token", vec![tokens(2, 28_800)]);
    std::fs::rename(&root, dir.path().join("away")).unwrap();
    for _ in 0..2 {
        assert!(matches!(
            sign_in.lease().await,
            Err(GithubError::NotSaved(_))
        ));
    }
    std::fs::rename(dir.path().join("away"), &root).unwrap();
    assert_eq!(sign_in.lease().await.unwrap().token(), "ghu_access2");
    let text = std::fs::read_to_string(root.join(FILE_NAME)).unwrap();
    assert!(text.contains("ghr_refresh2"));
}

#[tokio::test]
async fn wenlan_removed_on_github_right_after_the_yes_ends_the_wait() {
    let fake = github(vec![tokens(1, 28_800)]);
    fake.on("GET /api/user", vec![(401, json!({}))]);
    let dir = tempfile::tempdir().unwrap();
    let sign_in = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    sign_in.start().await.unwrap();
    let status = sign_in.check().await.unwrap();
    assert_eq!(status.state, GithubSignInState::SignedOut);
    assert_eq!(status.problem, Some(GithubSignInProblem::Refused));
}

#[tokio::test]
async fn a_token_about_to_end_is_renewed_once_and_saved_first() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 60).await;
    fake.on(
        "POST /token",
        vec![
            tokens(2, 28_800),
            refused("incorrect_client_credentials"), // a refresh token used twice
        ],
    );
    let (one, two) = tokio::join!(
        async { sign_in.lease().await.unwrap().token().to_owned() },
        async { sign_in.lease().await.unwrap().token().to_owned() },
    );
    assert_eq!((one.as_str(), two.as_str()), ("ghu_access2", "ghu_access2"));
    let renewals: Vec<_> = fake
        .seen("POST /token")
        .into_iter()
        .filter(|seen| seen.all.contains("grant_type=refresh_token"))
        .collect();
    assert_eq!(renewals.len(), 1);
    assert!(renewals[0].all.contains("refresh_token=ghr_refresh1"));
    // The new pair is what a restart finds.
    let text = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
    assert!(text.contains("ghr_refresh2") && !text.contains("ghr_refresh1"));
}

#[tokio::test]
async fn nothing_renews_a_token_while_it_is_used() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 28_800).await;
    let held = sign_in.lease().await.unwrap();
    sign_in.renew_next_time(&held.token);
    fake.on("POST /token", vec![tokens(2, 28_800)]);
    let before = fake.seen("POST /token").len();
    let waiting = tokio::time::timeout(Duration::from_millis(200), sign_in.lease()).await;
    assert!(waiting.is_err(), "waits for the first use to end");
    assert_eq!(fake.seen("POST /token").len(), before);
    drop(held);
    assert_eq!(sign_in.lease().await.unwrap().token(), "ghu_access2");
}

#[tokio::test]
async fn ux_sign_1_a_refused_sign_in_asks_to_sign_in_again() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 60).await;
    // A bad moment at GitHub is not a refusal.
    fake.on(
        "POST /token",
        vec![(503, json!({})), refused("incorrect_client_credentials")],
    );
    assert!(matches!(
        sign_in.lease().await,
        Err(GithubError::TryLater(_))
    ));
    assert_eq!(sign_in.status().state, GithubSignInState::SignedIn);
    assert_eq!(sign_in.lease().await.unwrap_err(), GithubError::SignInAgain);
    let status = sign_in.status();
    assert_eq!(status.state, GithubSignInState::SignInAgain);
    assert_eq!(status.login.as_deref(), Some("alex"), "whose it was");
    let again = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    assert_eq!(again.status().state, GithubSignInState::SignInAgain);
    assert_eq!(again.lease().await.unwrap_err(), GithubError::SignInAgain);
    let text = std::fs::read_to_string(dir.path().join(FILE_NAME)).unwrap();
    assert!(!text.contains("gh"), "no dead token is kept: {text}");
}

#[tokio::test]
async fn signing_out_wins_over_a_renewal_on_its_way() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 60).await;
    fake.on("POST /token", vec![tokens(2, 28_800)]);
    fake.slow(Duration::from_millis(300));
    let before = fake.seen("POST /token").len();
    let leasing = tokio::spawn({
        let sign_in = sign_in.clone();
        async move { sign_in.lease().await }
    });
    while fake.seen("POST /token").len() == before {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    sign_in.sign_out().unwrap();
    assert_eq!(leasing.await.unwrap().unwrap_err(), GithubError::SignedOut);
    assert!(!dir.path().join(FILE_NAME).exists());
}

#[tokio::test]
async fn only_a_clear_answer_says_a_repository_is_private() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 28_800).await;
    let about = |name: &str, private: bool, visibility: &str| json!({"full_name": name, "private": private, "visibility": visibility});
    let lease = sign_in.lease().await.unwrap();
    use RepositoryAccess::*;
    for (status, body, expected) in [
        (200, about("alex/journal", true, "private"), Private),
        (200, about("Alex/Journal", true, "private"), Private),
        (200, about("alex/journal", false, "public"), NotPrivate),
        // A company's own: everyone in it can read it.
        (200, about("alex/journal", true, "internal"), NotPrivate),
        (200, about("alex/diary", true, "private"), Moved),
        (301, json!({}), Moved),
        (404, json!({"message": "Not Found"}), NotAllowed),
        (
            403,
            json!({"message": "Resource not accessible"}),
            NotAllowed,
        ),
    ] {
        fake.on("GET /api/repos/alex/journal", vec![(status, body.clone())]);
        assert_eq!(
            sign_in.repository(&lease, "alex/journal").await,
            Ok(expected),
            "{status} {body}"
        );
    }
    for (status, body) in [
        (500, json!({})),
        (200, json!({"private": true})),
        (429, json!({})),
    ] {
        fake.on("GET /api/repos/alex/journal", vec![(status, body)]);
        assert!(sign_in.repository(&lease, "alex/journal").await.is_err());
    }
    let asked = fake.seen("GET /api/repos/alex/journal");
    assert!(asked[0]
        .all
        .to_lowercase()
        .contains("authorization: bearer ghu_access1"));
    // Nothing that is not a plain name reaches GitHub.
    for slug in [
        "alex",
        "../user",
        "alex/..",
        "alex/a/b",
        "alex/a?x=1",
        "alex/ü",
    ] {
        assert_eq!(sign_in.repository(&lease, slug).await, Ok(NotAllowed));
    }
}

#[tokio::test]
async fn a_token_github_stopped_taking_is_renewed_the_next_time() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 28_800).await;
    fake.on("GET /api/repos/alex/journal", vec![(401, json!({}))])
        .on("POST /token", vec![refused("bad_refresh_token")]);
    let lease = sign_in.lease().await.unwrap();
    assert!(sign_in.repository(&lease, "alex/journal").await.is_err());
    drop(lease);
    assert_eq!(sign_in.lease().await.unwrap_err(), GithubError::SignInAgain);
}

#[tokio::test]
async fn signing_out_ends_a_lease_and_leaves_no_file() {
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let sign_in = signed_in(&fake, dir.path(), 28_800).await;
    // As a daemon stopped while it saved leaves it.
    let left = format!(".{FILE_NAME}.1.abc.tmp");
    std::fs::write(dir.path().join(left), "ghu_access1").unwrap();
    let lease = sign_in.lease().await.unwrap();
    sign_in.sign_out().unwrap();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    assert_eq!(
        sign_in.repository(&lease, "alex/journal").await,
        Err(GithubError::SignedOut)
    );
    assert!(fake.seen("GET /api/repos/alex/journal").is_empty());
}

#[cfg(unix)]
#[tokio::test]
async fn the_file_is_the_persons_only_and_one_others_could_read_is_not_used() {
    use std::os::unix::fs::PermissionsExt;
    let fake = FakeGithub::start();
    let dir = tempfile::tempdir().unwrap();
    let _ = signed_in(&fake, dir.path(), 28_800).await;
    let path = dir.path().join(FILE_NAME);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let again = GithubSignIn::open(dir.path(), fake.urls()).unwrap();
    assert_eq!(again.status().state, GithubSignInState::SignedOut);
    assert!(!path.exists(), "it does not lie open either");
}

#[tokio::test]
async fn a_sign_in_that_cannot_be_saved_is_not_one() {
    let fake = github(vec![tokens(1, 28_800)]);
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("data");
    let sign_in = GithubSignIn::open(&root, fake.urls()).unwrap();
    // Said before the person types anything on GitHub.
    assert!(matches!(
        sign_in.start().await,
        Err(GithubError::NotSaved(_))
    ));
    assert!(fake.seen("POST /device").is_empty());
    std::fs::create_dir(&root).unwrap();
    sign_in.start().await.unwrap();
    std::fs::remove_dir(&root).unwrap();
    assert!(matches!(
        sign_in.check().await,
        Err(GithubError::NotSaved(_))
    ));
    assert_eq!(sign_in.status().state, GithubSignInState::SignedOut);
}
